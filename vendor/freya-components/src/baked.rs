//! Pictures that carry their effects, made off the UI thread.
//!
//! An element can cut rounded rectangles out of what it draws, draw it grey and cast a soft shadow of its shape
//! (`EffectExt::cut_outs`, `desaturate`, `silhouette_shadow`). Drawn live, the shadow is a blur filter over a layer the size of the
//! element, run again in every frame the element is painted: a millisecond and more for one 56 px icon, four times that at twice
//! the scale.
//!
//! A picture viewer ([`SvgViewer`](crate::svg_viewer::SvgViewer), [`ImageViewer`](crate::image_viewer::ImageViewer)) that is given
//! those effects does not draw them live once it can help it. When its raster is in, it asks a worker to draw the effects round
//! the raster once, with the very layer the render pipeline draws them with (`freya_core::layer_effects`), and from then on draws
//! the result as one image. The picture is cached like the raster is, under a key of everything that makes it what it is: the
//! raster (the icon, its size and its colour scheme), the effects and the scale. Until it lands the viewer draws the picture
//! without its shadow, which is cheap, and a cut-out that is part way through fading in or out is drawn live, so the animation
//! is exact: the picture baked for a fading cut-out is the one for the cut-out at rest, which is ready by the time it has faded.

use std::{
    cell::Cell,
    hash::{Hash, Hasher},
    rc::Rc,
    sync::LazyLock,
};

use anyhow::Context;
use async_lock::Semaphore;
use bytes::Bytes;
use freya_core::{
    data::{CutOut, EffectData, SilhouetteShadow},
    elements::image::*,
    layer_effects::{EffectLayer, combined_desaturation, draw_cut_out},
    prelude::*,
};
use freya_engine::prelude::{
    AlphaType, ClipOp, ColorType, Data, ImageInfo, Paint, SaveLayerRec, SkRRect, SkRect,
    raster_from_data, wrap_pixels,
};
use torin::prelude::{Position, Size};

use crate::cache::*;

/// Limit the pictures baked in parallel: each is a blur over a layer, on a worker the UI thread is not waiting for.
static BAKE_LIMIT: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(2));

thread_local! {
    static LANDED: Cell<usize> = const { Cell::new(0) };
    static LIVE_ONLY: Cell<bool> = const { Cell::new(false) };
}

/// How many baked pictures have landed in the cache of the calling thread's windows. A count for tests: a picture that is drawn
/// from a baked one has been counted here, and one that is drawn live has not.
pub fn bakes_landed() -> usize {
    LANDED.with(Cell::get)
}

/// Draws the effects live, in every frame, on this thread's windows, as an element does that has them and holds no picture. For a
/// test that compares a baked picture with the live effect, and for a measurement of what baking saves. Off by default.
pub fn set_live_only(live_only: bool) {
    LIVE_ONLY.with(|flag| flag.set(live_only));
}

/// The effects of a viewer that are baked into its picture: the part of its [`EffectData`] that changes what is drawn inside its
/// own box.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BakedEffects {
    /// The cut-outs that show at all.
    cut_outs: Vec<CutOut>,
    /// How far the picture is desaturated, `0.0` to `1.0`.
    desaturate: f32,
    shadow: Option<SilhouetteShadow>,
}

impl BakedEffects {
    /// The effects `effect` asks for, `None` when it asks for none.
    fn of(effect: &EffectData) -> Option<Self> {
        let cut_outs: Vec<CutOut> = effect
            .cut_outs
            .iter()
            .copied()
            .filter(|cut| cut.strength > 0.0)
            .collect();
        let desaturate = effect.desaturate.unwrap_or(0.0);
        let shadow = effect.silhouette_shadow;
        let any =
            !cut_outs.is_empty() || combined_desaturation([desaturate]) > 0.0 || shadow.is_some();
        any.then_some(Self {
            cut_outs,
            desaturate,
            shadow,
        })
    }

    fn desaturation(&self) -> f32 {
        combined_desaturation([self.desaturate])
    }

    /// Whether every cut-out is either fully out or not there: the effects are at rest, and a picture baked for them is what the
    /// live effects draw.
    fn settled(&self) -> bool {
        self.cut_outs.iter().all(|cut| cut.strength >= 1.0)
    }

    /// The effects with every cut-out that shows at all fully out: what a cut-out ends as while it fades in, and what it starts
    /// as while it fades out.
    fn at_rest(&self) -> Self {
        let mut rest = self.clone();
        for cut in &mut rest.cut_outs {
            cut.strength = 1.0;
        }
        rest
    }
}

impl Hash for BakedEffects {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for cut in &self.cut_outs {
            for number in [
                cut.x,
                cut.y,
                cut.width,
                cut.height,
                cut.radius,
                cut.strength,
            ] {
                number.to_bits().hash(state);
            }
        }
        self.cut_outs.len().hash(state);
        self.desaturate.to_bits().hash(state);
        match &self.shadow {
            None => 0_u8.hash(state),
            Some(shadow) => {
                1_u8.hash(state);
                for number in [shadow.x, shadow.y, shadow.sigma, shadow.sharp] {
                    number.to_bits().hash(state);
                }
                (
                    shadow.colour.r(),
                    shadow.colour.g(),
                    shadow.colour.b(),
                    shadow.colour.a(),
                )
                    .hash(state);
            }
        }
    }
}

/// Where the raster goes in a baked picture, in device pixels.
#[derive(Clone, Copy, Debug, Hash, PartialEq)]
struct Geometry {
    /// The raster's own size.
    source: (i32, i32),
    /// The size the raster is drawn at inside the box it is given: the largest that fits, as the image element draws it.
    picture: (i32, i32),
    /// The room round it, along each axis, for the shadow.
    margin: (i32, i32),
}

impl Geometry {
    fn new(
        source: (i32, i32),
        box_px: (f32, f32),
        shadow: Option<SilhouetteShadow>,
        scale: f32,
    ) -> Self {
        let ratio = (box_px.0 / source.0 as f32).min(box_px.1 / source.1 as f32);
        let fit = |side: i32| ((side as f32 * ratio).round() as i32).max(1);
        let margin = shadow.map_or((0, 0), |shadow| {
            let (x, y) = shadow.outset(scale);
            (x.ceil() as i32, y.ceil() as i32)
        });
        Self {
            source,
            picture: (fit(source.0), fit(source.1)),
            margin,
        }
    }

    /// The size of the baked picture.
    fn whole(&self) -> (i32, i32) {
        (
            self.picture.0 + self.margin.0 * 2,
            self.picture.1 + self.margin.1 * 2,
        )
    }
}

/// The raster's pixels as premultiplied RGBA rows, read by the UI thread (a buffer a worker allocated would be freed by this one).
fn pixels_of(handle: &ImageHandle) -> Option<Vec<u8>> {
    let (width, height) = (handle.image.width(), handle.image.height());
    let info = ImageInfo::new(
        (width, height),
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    );
    let row_bytes = width as usize * 4;
    let mut pixels = vec![0; row_bytes * height as usize];
    handle
        .image
        .peek_pixels()?
        .read_pixels(&info, &mut pixels, row_bytes, (0, 0))
        .then_some(pixels)
}

/// Draws the raster in `source` with `effects` into `out`, a zeroed buffer of the baked picture's size.
///
/// It is what the render pipeline does for an image element that has the effects, step for step: a layer with the effects' paint,
/// the image drawn into it and clipped to its box, the cut-outs taken out of it, and the layer composed.
fn bake_into(
    source: &[u8],
    geometry: Geometry,
    effects: &BakedEffects,
    sampling: SamplingMode,
    scale: f32,
    out: &mut [u8],
) -> anyhow::Result<()> {
    let (source_width, source_height) = geometry.source;
    let info = ImageInfo::new(
        (source_width, source_height),
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    );
    // Safety: `source` outlives `image`, which is dropped before this function returns.
    let image = raster_from_data(
        &info,
        unsafe { Data::new_bytes(source) },
        source_width as usize * 4,
    )
    .context("Failed to read the raster to bake.")?;

    let (width, height) = geometry.whole();
    let out_info = ImageInfo::new(
        (width, height),
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    );
    let mut surface = wrap_pixels(&out_info, out, width as usize * 4, None)
        .context("Failed to create the surface to bake on.")?;
    let canvas = surface.canvas();

    let origin = (geometry.margin.0 as f32, geometry.margin.1 as f32);
    let picture = SkRect::from_xywh(
        origin.0,
        origin.1,
        geometry.picture.0 as f32,
        geometry.picture.1 as f32,
    );
    let desaturation = effects.desaturation();
    let layered = !effects.cut_outs.is_empty() || desaturation > 0.0 || effects.shadow.is_some();
    if layered {
        let layer = EffectLayer::new(desaturation, effects.shadow, scale);
        let bounds = picture.with_outset(layer.outset);
        canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(&layer.paint));
    }
    canvas.save();
    canvas.clip_rrect(SkRRect::new_rect(picture), ClipOp::Intersect, true);
    let mut paint = Paint::default();
    paint.set_anti_alias(true);
    canvas.draw_image_rect_with_sampling_options(
        &image,
        None,
        picture,
        sampling.sampling_options(),
        &paint,
    );
    canvas.restore();
    for cut in &effects.cut_outs {
        draw_cut_out(canvas, cut, origin, scale);
    }
    if layered {
        canvas.restore();
    }
    Ok(())
}

/// [`bake_into`] on a worker thread.
///
/// Both buffers are made here, by the thread the picture is shown from, and the worker only reads one and draws into the other:
/// a buffer the worker allocated would be freed by this thread, which takes the lock of the worker's malloc arena to do it and
/// sleeps on it for as long as whoever holds that lock is not running (see `svg_viewer::rasterize_off_thread`). What the worker
/// allocates for itself (the layer and the filter's scratch) it frees itself.
async fn bake_off_thread(
    source: Vec<u8>,
    geometry: Geometry,
    effects: BakedEffects,
    sampling: SamplingMode,
    scale: f32,
) -> anyhow::Result<ImageHandle> {
    let _permit = BAKE_LIMIT.acquire().await;
    let (width, height) = geometry.whole();
    let pixels = vec![0; width as usize * height as usize * 4];
    let (_source, pixels, baked) = thread(move || {
        let mut pixels = pixels;
        let baked = bake_into(&source, geometry, &effects, sampling, scale, &mut pixels);
        (source, pixels, baked)
    })
    .await;
    baked?;
    ImageHandle::from_rgba(
        width as u32,
        height as u32,
        Bytes::from(pixels),
        AlphaType::Premul,
    )
    .context("Failed to make the baked picture.")
}

/// What a viewer hands over to draw its picture with the effects baked in. `None` when the picture is to be drawn as it is: the
/// effects are none, the viewer's box has no fixed size, or the picture is drawn in a way the baked one does not follow.
///
/// `frame` is the empty box the picture sits in, with the viewer's layout and handlers. `live` is the picture drawn by the viewer
/// with the `EffectData` it is given: all the effects as they are drawn live, or the live ones without the shadow.
pub(crate) fn bake(
    handle: &ImageHandle,
    effect: &EffectData,
    layout: &LayoutData,
    image_data: &ImageData,
    asset_age: AssetAge,
    frame: impl FnOnce() -> Element,
    live: impl Fn(&EffectData) -> Element,
) -> Option<Element> {
    if LIVE_ONLY.with(Cell::get) {
        return None;
    }
    let effects = BakedEffects::of(effect)?;
    let (Size::Pixels(width), Size::Pixels(height)) = (&layout.width, &layout.height) else {
        return None;
    };
    let plain = ImageData {
        sampling_mode: image_data.sampling_mode.clone(),
        snap_to_grid: image_data.snap_to_grid,
        ..ImageData::default()
    };
    if plain != *image_data {
        return None;
    }
    let mut rest = effect.clone();
    rest.cut_outs.clear();
    rest.desaturate = None;
    rest.silhouette_shadow = None;
    let pending = if effects.shadow.is_some() {
        let mut without = effect.clone();
        without.silhouette_shadow = None;
        live(&without)
    } else {
        live(effect)
    };
    Some(
        BakedPicture {
            handle: handle.clone(),
            effects,
            box_px: (width.get(), height.get()),
            sampling_mode: image_data.sampling_mode.clone(),
            rest,
            asset_age,
            frame: frame(),
            live: live(effect),
            pending,
        }
        .into_element(),
    )
}

/// `frame` with `child` inside it.
fn with_child(frame: Element, child: Element) -> Element {
    match frame {
        Element::Element {
            key,
            element,
            mut elements,
        } => {
            elements.push(child);
            Element::Element {
                key,
                element,
                elements,
            }
        }
        other => other,
    }
}

#[derive(PartialEq)]
struct BakedPicture {
    handle: ImageHandle,
    effects: BakedEffects,
    /// The viewer's box, in logical pixels.
    box_px: (f32, f32),
    sampling_mode: SamplingMode,
    /// The effects the viewer has that are not baked: they stay on the picture as it is drawn.
    rest: EffectData,
    asset_age: AssetAge,
    frame: Element,
    /// The picture with every effect drawn live.
    live: Element,
    /// The picture with the effects drawn live except the shadow: what shows while the baked one is made.
    pending: Element,
}

impl Component for BakedPicture {
    fn render(&self) -> impl IntoElement {
        let scale = *Platform::get().current_window().scale_factor.read() as f32;
        let at_rest = self.effects.at_rest();
        let geometry = Geometry::new(
            (self.handle.image.width(), self.handle.image.height()),
            (self.box_px.0 * scale, self.box_px.1 * scale),
            at_rest.shadow,
            scale,
        );
        let asset_config = AssetConfiguration::new(
            (
                self.handle.image.unique_id(),
                &at_rest,
                geometry,
                scale.to_bits(),
                &self.sampling_mode,
            ),
            self.asset_age,
        );
        use_asset(&asset_config);
        let mut asset_cacher = use_hook(AssetCacher::get);

        use_side_effect_with_deps(
            &(
                asset_config.clone(),
                self.handle.clone(),
                at_rest,
                geometry,
                self.sampling_mode.clone(),
                scale,
            ),
            move |(asset_config, handle, effects, geometry, sampling, scale)| {
                if !matches!(
                    asset_cacher.read_asset(asset_config),
                    Some(Asset::Pending) | Some(Asset::Error(_))
                ) {
                    return;
                }
                let Some(source) = pixels_of(handle) else {
                    asset_cacher.update_asset(
                        asset_config.clone(),
                        Asset::Error("The raster to bake has no pixels to read.".to_owned()),
                    );
                    return;
                };
                asset_cacher.update_asset(asset_config.clone(), Asset::Loading);
                let asset_config = asset_config.clone();
                let (geometry, effects, sampling, scale) =
                    (*geometry, effects.clone(), sampling.clone(), *scale);
                spawn_in_window(async move {
                    match bake_off_thread(source, geometry, effects, sampling, scale).await {
                        Ok(baked) => {
                            LANDED.with(|count| count.set(count.get() + 1));
                            asset_cacher.update_asset(asset_config, Asset::Cached(Rc::new(baked)));
                        }
                        Err(err) => {
                            asset_cacher.update_asset(asset_config, Asset::Error(err.to_string()));
                        }
                    }
                });
            },
        );

        if !self.effects.settled() {
            return self.live.clone();
        }
        match asset_cacher.read_asset(&asset_config) {
            Some(Asset::Cached(asset)) => {
                let baked = asset
                    .downcast_ref::<ImageHandle>()
                    .expect("A baked picture is an image")
                    .clone();
                let picture = image(baked)
                    .image_data(ImageData {
                        sampling_mode: self.sampling_mode.clone(),
                        aspect_ratio: AspectRatio::Fit,
                        image_cover: ImageCover::Fill,
                        snap_to_grid: true,
                        ..ImageData::default()
                    })
                    .position(
                        Position::new_absolute()
                            .left(-(geometry.margin.0 as f32) / scale)
                            .top(-(geometry.margin.1 as f32) / scale),
                    )
                    .effect(self.rest.clone())
                    .into_element();
                with_child(self.frame.clone(), picture)
            }
            // A bake that failed leaves the effects live: exact, and slower.
            Some(Asset::Error(_)) => self.live.clone(),
            _ => self.pending.clone(),
        }
    }
}
