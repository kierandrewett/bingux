//! What opening the calendar popup costs the plugin thread, counted in renders: a day of the month grid renders when what it shows
//! changes, not each time the grid does. The grid renders again when it gets the keyboard and when the model catches up, and a cell
//! that compared the handler it is given (a new one each time) rendered all 42 each time: 126 renders, 62 ms of layout, in the one
//! turn that opened the popup.

mod common;
use common::Calendar;

#[test]
fn opening_the_popup_renders_each_day_of_the_grid_once() {
    bingux_ui::embed::time_frame_stages();
    let _ = bingux_ui::embed::take_component_times();
    let _calendar = Calendar::new();
    let times = bingux_ui::embed::take_component_times();
    let days = times
        .iter()
        .find(|(name, ..)| name.ends_with("::DayCell"))
        .map_or(0, |(_, _, count)| *count);
    assert!(days >= 42, "the grid's days were drawn: {times:?}");
    assert!(
        days <= 42 + 6,
        "42 days and a few whose state changed (the focused one) render, not the whole grid again: {days} renders in {times:?}"
    );
}
