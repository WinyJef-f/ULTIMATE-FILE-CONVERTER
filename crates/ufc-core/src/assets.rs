//! Runtime assets compiled into the binary (redistributable; see THIRD-PARTY-NOTICES).

/// DejaVu Sans (Bitstream Vera license + public-domain DejaVu changes).
pub static DEJAVU_SANS: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans.ttf");
/// DejaVu Sans Mono, used for text rendering and text-to-PDF.
pub static DEJAVU_SANS_MONO: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSansMono.ttf");
