//! The pictures of the Account page, built into the plugin: the plugin is a library the compositor loads and finds no files beside it.

const AVATARS: [&[u8]; 6] = [
    include_bytes!("../assets/avatar-1.svg"),
    include_bytes!("../assets/avatar-2.svg"),
    include_bytes!("../assets/avatar-3.svg"),
    include_bytes!("../assets/avatar-4.svg"),
    include_bytes!("../assets/avatar-5.svg"),
    include_bytes!("../assets/avatar-6.svg"),
];

/// The picture `index` of the Account page, an SVG.
pub fn avatar(index: usize) -> &'static [u8] {
    AVATARS[index % AVATARS.len()]
}
