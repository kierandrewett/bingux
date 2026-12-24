//! Component tests of the installer's pages: each page of the wizard is drawn in the card's tree on its own, and what the layout
//! says is read back (`EmbedRoot::components`). The contract tests hold what pixels cannot show about the plugin; these hold where
//! the page puts its parts.

use std::time::Duration;

use bingux_shell_installer::client::Event;
use bingux_shell_installer::probe::Probe;
use bingux_shell_installer::ui::{Bus, View, root};
use bingux_shell_installer::wizard::{Msg, Page, Wizard};
use bingux_ui::desktop::KioskMetrics;
use bingux_ui::embed::{Appearance, EmbedRoot, Shared};

const DISPLAY: (f32, f32) = (1280.0, 800.0);
const BAR: f32 = 32.0;

const PAGES: [Page; 13] = [
    Page::Welcome,
    Page::Keyboard,
    Page::Network,
    Page::Timezone,
    Page::Hostname,
    Page::Disk,
    Page::Partitions,
    Page::Storage,
    Page::Account,
    Page::Summary,
    Page::Progress,
    Page::Finished,
    Page::Error,
];

/// The card's tree with the wizard on `page`, laid out.
fn card_on(page: Page, display: (f32, f32), scale: f64) -> (EmbedRoot, KioskMetrics) {
    let mut wizard = Wizard::new();
    wizard.page = page;
    card_of(wizard, display, scale)
}

/// The card's tree drawing `wizard`, laid out.
fn card_of(wizard: Wizard, display: (f32, f32), scale: f64) -> (EmbedRoot, KioskMetrics) {
    let metrics = KioskMetrics::wide(display, BAR);
    let view = Shared::new(View {
        serial: 0,
        wizard: std::rc::Rc::new(wizard),
        metrics,
        flat: true,
    });
    let bus = Bus::default();
    let mut tree = EmbedRoot::new(
        move || root(view.clone(), bus.clone()),
        metrics.frame(),
        scale,
        Appearance::default(),
    );
    tree.settle(Duration::from_millis(800));
    (tree, metrics)
}

/// A wizard on the Disk page that has probed a laptop disk and a blank one, with `chosen` picked.
fn on_the_disk_page(chosen: &str) -> Wizard {
    const GIB: u64 = 1 << 30;
    let mut wizard = Wizard::new();
    wizard.page = Page::Disk;
    let probe = Probe::from_data(&serde_json::json!({
        "firmware": "uefi",
        "disks": [
            {"path": "/dev/vda", "model": "QEMU HARDDISK", "size_bytes": 64 * GIB, "partition_table": "gpt",
             "free_bytes": 64 * GIB, "partitions": []},
            {"path": "/dev/sda", "model": "Samsung SSD 980", "size_bytes": 500 * GIB, "partition_table": "gpt",
             "free_bytes": 150 * GIB, "other_os": ["Windows 11"],
             "partitions": [
                {"path": "/dev/sda1", "fstype": "vfat", "size_bytes": GIB / 2},
                {"path": "/dev/sda2", "fstype": "ntfs", "size_bytes": 200 * GIB, "os": "Windows 11",
                 "shrinkable": true, "min_bytes": 95 * GIB},
             ]},
        ],
        "capabilities": {"storage_modes": ["erase", "free_space", "alongside", "manual"]},
    }))
    .expect("a probe the plugin reads");
    wizard.on_event(Event::Probed(probe));
    wizard.update(Msg::ChooseDisk(chosen.to_owned()));
    wizard
}

/// The chosen disk's badge sits at the end of its card's title row, inside the card, as wide as its word; no other card has one.
#[test]
fn the_chosen_disk_carries_its_badge_inside_its_card() {
    for display in [DISPLAY, (1920.0, 1080.0)] {
        for chosen in ["/dev/vda", "/dev/sda"] {
            let (tree, metrics) = card_of(on_the_disk_page(chosen), display, 1.0);
            let badges: Vec<_> = tree
                .components("KioskPill")
                .into_iter()
                .filter(|pill| pill.label == "Selected")
                .collect();
            assert_eq!(
                badges.len(),
                1,
                "{chosen} at {display:?}: one badge: {badges:?}"
            );
            let badge = badges[0].rect;
            let ui = metrics.ui_scale();
            let scroll = tree.components("KioskScroll")[0].rect;
            let left =
                ((metrics.inner().0 - bingux_ui::desktop::kiosk_gutter(ui) - 8.0) * 0.42).round();
            let card_end = scroll.x + left;
            assert!(
                badge.x + badge.width <= card_end - (16.0 * ui).round() + 1.0,
                "{chosen} at {display:?}: the badge ends at {}, inside the card's padding (the card ends at {card_end}): {badge:?}",
                badge.x + badge.width
            );
            assert!(
                badge.width > 40.0 * ui,
                "{chosen} at {display:?}: the badge is as wide as its word, not a dot: {badge:?}"
            );
        }
    }
}

/// Where the card's footer starts, less the gap over it, in the card's own coordinates: a page that is in the body ends there.
fn body_limit(metrics: &KioskMetrics) -> f32 {
    let pad = metrics.pad();
    let (_, inner_height) = metrics.inner();
    pad + inner_height - metrics.footer() - (pad * 0.6).round()
}

/// What a page is made of ends above the footer's gap, on every page, at every display the card is drawn for.
#[test]
fn nothing_on_a_page_runs_under_the_footer() {
    for display in [DISPLAY, (1920.0, 1080.0), (1024.0, 640.0)] {
        for page in PAGES {
            let (tree, metrics) = card_on(page, display, 1.0);
            let limit = body_limit(&metrics);
            for name in [
                "KioskSwitchRow",
                "KioskOption",
                "KioskField",
                "KioskNotice",
                "KioskScroll",
                "KioskLog",
            ] {
                for found in tree.components(name) {
                    let end = found.rect.y + found.rect.height;
                    assert!(
                        end <= limit + 0.5,
                        "{page:?} at {display:?}: a {name} ends at {end}, the footer's gap starts at {limit}: {:?}",
                        found.rect
                    );
                }
            }
        }
    }
}

/// The Summary pins the consent row under what scrolls: it is the last row of the body, and it ends at the footer's gap.
#[test]
fn the_summary_pins_its_consent_row_at_the_foot_of_the_body() {
    let (tree, metrics) = card_on(Page::Summary, DISPLAY, 1.0);
    let limit = body_limit(&metrics);
    let consent = tree.components("KioskSwitchRow");
    assert_eq!(consent.len(), 1, "one consent row: {consent:?}");
    let end = consent[0].rect.y + consent[0].rect.height;
    assert!(
        (limit - end).abs() <= 1.5,
        "the consent row ends at {end}, at the footer's gap {limit}: {:?}",
        consent[0].rect
    );
    let scroll = tree.components("KioskScroll");
    assert_eq!(scroll.len(), 1, "one scrolling part: {scroll:?}");
    assert!(
        scroll[0].rect.y + scroll[0].rect.height <= consent[0].rect.y,
        "the scrolling part ends over the consent row: {:?} {:?}",
        scroll[0].rect,
        consent[0].rect
    );
}

/// The time zone page's map is made by a worker, not in the page's own turn: the thread that draws a page is shared by every
/// plugin, and a 62 KB picture drawn in place stalls them all.
///
/// Counted, not timed. A wall-clock bound on the first turn had to be a few milliseconds over what a page without a picture costs,
/// and the page's 400 dots alone cost that much in a debug build; on a machine whose cores are shared the same turn stood
/// 60 to 100 ms in a queue now and then, and the quickest of three turns was no better. The viewer counts the pictures the
/// calling thread draws itself.
#[test]
fn the_map_is_rasterised_off_the_plugin_thread() {
    let begun = in_place::begun();
    let drawn_here = in_place::drawn_here();
    // Settled: the worker has had the time to make the picture.
    let (_tree, _) = card_on(Page::Timezone, DISPLAY, 1.0);
    assert!(
        in_place::begun() > begun,
        "the page starts making a picture of the map"
    );
    assert_eq!(
        in_place::drawn_here(),
        drawn_here,
        "the page's own turn drew a picture"
    );
}

/// The count above sees what it is there for: a viewer that is not told to use a worker draws its picture in its own turn.
#[test]
fn a_picture_drawn_in_the_page_s_own_turn_shows_in_the_count() {
    let drawn_here = in_place::drawn_here();
    let mut tree = EmbedRoot::new(in_place::map, DISPLAY, 1.0, Appearance::default());
    tree.settle(Duration::from_millis(200));
    let after = in_place::drawn_here();
    assert!(
        after > drawn_here,
        "a viewer with no worker draws in the turn: the count went from {drawn_here} to {after}"
    );
}

/// The map as a viewer draws it by default, in place, at the size the time zone page gives it on `DISPLAY`, and the viewer's counts.
mod in_place {
    use bingux_shell_installer::timezones::MAP_SVG;
    use bingux_ui::embed::view::*;

    pub fn map() -> Element {
        SvgViewer::new(ImageSource::from((MAP_SVG.as_ptr() as usize, MAP_SVG)))
            .width(Size::px(728.0))
            .height(Size::px(293.0))
            .show_loader(false)
            .into_element()
    }

    /// The pictures this thread has begun, on a worker or in place.
    pub fn begun() -> usize {
        rasterizations_begun()
    }

    /// The pictures this thread drew itself.
    pub fn drawn_here() -> usize {
        rasterizations_in_place()
    }
}
