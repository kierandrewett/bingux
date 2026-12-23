//! Component tests of the installer's pages: each page of the wizard is drawn in the card's tree on its own, and what the layout
//! says is read back (`EmbedRoot::components`). The contract tests hold what pixels cannot show about the plugin; these hold where
//! the page puts its parts.

use std::time::Duration;

use bingux_shell_installer::ui::{Bus, View, root};
use bingux_shell_installer::wizard::{Page, Wizard};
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
    let metrics = KioskMetrics::wide(display, BAR);
    let mut wizard = Wizard::new();
    wizard.page = page;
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

/// The time zone page's map is rasterised on a worker: the page's first turn costs about what a page without a picture costs.
#[test]
fn the_map_is_rasterised_off_the_plugin_thread() {
    fn first_turn(page: Page) -> Duration {
        let metrics = KioskMetrics::wide(DISPLAY, BAR);
        let mut wizard = Wizard::new();
        wizard.page = page;
        let view = Shared::new(View {
            serial: 0,
            wizard: std::rc::Rc::new(wizard),
            metrics,
            flat: true,
        });
        let bus = Bus::default();
        let begun = std::time::Instant::now();
        let mut tree = EmbedRoot::new(
            move || root(view.clone(), bus.clone()),
            metrics.frame(),
            1.0,
            Appearance::default(),
        );
        tree.tick(std::time::Instant::now());
        let took = begun.elapsed();
        tree.settle(Duration::from_millis(800));
        took
    }
    // The quickest of three, so that one turn that lost its core does not decide it.
    let zone = (0..3).map(|_| first_turn(Page::Timezone)).min().unwrap();
    let plain = (0..3).map(|_| first_turn(Page::Hostname)).min().unwrap();
    eprintln!("first turn: time zone page {zone:?}, hostname page {plain:?}");
    assert!(
        zone < plain + Duration::from_millis(20),
        "the time zone page's first turn took {zone:?}, a page without a picture {plain:?}"
    );
}
