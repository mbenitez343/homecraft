//! Styles. A theme gives every colour the screens use twice, once for the
//! normal screen and once for OLED mode, plus its `Look`: typeface, corners,
//! how focus shows and what sits behind the screens. Screens only read
//! `App::pal` and `App::look`, so a new style is one more entry in `THEMES`.
//!
//! Chosen in `config.json` → `settings.theme` (the id); an unknown or missing
//! id falls back to the first theme.

use crate::gfx::{Color, Gfx, Rect};
use crate::text::Family;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg_top: Color,
    pub bg_bottom: Color,
    pub sidebar: Color,
    pub divider: Color,
    pub field: Color,
    pub selected: Color,
    /// Text on a `selected` row.
    pub on_selected: Color,
    pub card: Color,
    pub card_focus: Color,
    /// A focused row in a list (Settings, the updates panel), where the text
    /// stays `text`: never inverted, unlike `card_focus` in Mono.
    pub row_focus: Color,
    /// Title and description on a `card_focus` card.
    pub focus_text: Color,
    pub focus_body: Color,
    /// The focus ring (cards skip it where `Look::card_ring` is off).
    pub ring: Color,
    pub panel_top: Color,
    pub panel_bottom: Color,
    pub toast: Color,
    pub icon_bg: Color,
    /// Buttons and switches when off.
    pub raised: Color,
    pub text: Color,
    /// Long text, such as an app's description: a step softer than `text`.
    pub body: Color,
    pub dim: Color,
    pub faint: Color,
    /// Focus ring, selection, primary buttons, updates.
    pub accent: Color,
    /// Text and marks on a filled `accent` surface.
    pub on_accent: Color,
    /// Installed, up to date.
    pub good: Color,
    /// Needs a look: a source answering from its saved copy, an app that wants root.
    pub warn: Color,
    pub bad: Color,
    /// Text on a filled `bad` surface.
    pub on_bad: Color,
    /// A hairline round surfaces, for themes whose surfaces are the same black
    /// as the background (OLED). Transparent means none.
    pub outline: Color,
}

impl Palette {
    /// A button's background and text. `primary`: the one a screen suggests.
    pub fn button(&self, focused: bool, primary: bool) -> (Color, Color) {
        match (focused, primary) {
            (true, _) => (self.accent, self.on_accent),
            (false, true) => (self.accent.alpha(0.2), self.accent),
            (false, false) => (self.raised, self.text),
        }
    }

    /// A filled surface, with the hairline edge when the palette has one.
    /// `fill` must be opaque: the edge is drawn under it.
    pub fn surface(&self, gfx: &mut Gfx, r: Rect, radius: f32, fill: Color) {
        if self.outline.3 > 0.0 {
            gfx.ring(r, radius, 1.5, self.outline.alpha(fill.3), fill);
        } else {
            gfx.rect(r, radius, fill);
        }
    }
}

/// Shapes and touches that are the same in normal and OLED mode, except
/// where a field says otherwise.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub family: Family,
    pub card_radius: f32,
    pub icon_radius: f32,
    /// Sidebar rows and the search field.
    pub row_radius: f32,
    /// 0: the sidebar fills the left edge with a divider. Otherwise it floats
    /// this far from the screen's edges, with `sidebar_radius` corners.
    pub sidebar_inset: f32,
    pub sidebar_radius: f32,
    /// How far the focused card grows on each side.
    pub lift: f32,
    /// The short accent bar on the selected sidebar row.
    pub mark: bool,
    /// Whether the focused card gets the ring too, or only its fill and lift.
    pub card_ring: bool,
    /// Soft colour blobs behind everything (never in OLED mode), which the
    /// see-through sidebar of Liquid Glass shows.
    pub blobs: bool,
}

pub struct Theme {
    pub id: &'static str,
    /// Shown in Settings; the same in every language.
    pub name: &'static str,
    pub look: Look,
    pub normal: Palette,
    /// For OLED panels: as much pure black as the design allows.
    pub oled: Palette,
}

impl Theme {
    pub fn palette(&self, oled: bool) -> Palette {
        if oled { self.oled } else { self.normal }
    }
}

const GREEN_NORMAL: Palette = Palette {
    bg_top: Color::hex(0x161a22),
    bg_bottom: Color::hex(0x0c0e12),
    sidebar: Color::hex(0x12151b),
    divider: Color::hex(0x232833),
    field: Color::hex(0x1a1e26),
    selected: Color::hex(0x1c2029),
    on_selected: Color::hex(0xf2f3f5),
    card: Color::hex(0x1d222c),
    card_focus: Color::hex(0x262c38),
    row_focus: Color::hex(0x262c38),
    focus_text: Color::hex(0xf2f3f5),
    focus_body: Color::hex(0x98a1b0),
    ring: Color::hex(0x8fd6a8),
    panel_top: Color::hex(0x20252f),
    panel_bottom: Color::hex(0x171a21),
    toast: Color::hex(0x2e3542),
    icon_bg: Color::hex(0x2b313d),
    raised: Color::hex(0x2a303c),
    text: Color::hex(0xf2f3f5),
    body: Color::hex(0xd4d8de),
    dim: Color::hex(0x98a1b0),
    faint: Color::hex(0x858e9e),
    accent: Color::hex(0x8fd6a8),
    on_accent: Color::hex(0x0e1d14),
    good: Color::hex(0x6cc6d9),
    warn: Color::hex(0xe3c069),
    bad: Color::hex(0xe5616b),
    on_bad: Color::hex(0x1a0a0b),
    outline: Color(0.0, 0.0, 0.0, 0.0),
};

const BLACK: Color = Color::hex(0x000000);

const fn white(a: f32) -> Color {
    Color(1.0, 1.0, 1.0, a)
}

/// The default style, Classic: Homecraft's own look.
pub const GREEN: Theme = Theme {
    id: "green",
    name: "Classic",
    look: Look {
        family: Family::Inter,
        card_radius: 20.0,
        icon_radius: 24.0,
        row_radius: 14.0,
        sidebar_inset: 0.0,
        sidebar_radius: 0.0,
        lift: 6.0,
        mark: true,
        card_ring: true,
        blobs: false,
    },
    normal: GREEN_NORMAL,
    // Pure black everywhere, so those pixels stay off: surfaces are told apart
    // by a hairline, focus by the accent ring.
    oled: Palette {
        bg_top: BLACK,
        bg_bottom: BLACK,
        sidebar: BLACK,
        divider: Color::hex(0x1c1e23),
        field: BLACK,
        selected: BLACK,
        card: BLACK,
        card_focus: BLACK,
        row_focus: BLACK,
        panel_top: BLACK,
        panel_bottom: BLACK,
        toast: BLACK,
        icon_bg: Color::hex(0x0c0d10),
        raised: BLACK,
        outline: Color::hex(0x2a2d34),
        ..GREEN_NORMAL
    },
};

const GLASS_NORMAL: Palette = Palette {
    bg_top: Color::hex(0x0d1a16),
    bg_bottom: Color::hex(0x0a0d18),
    sidebar: white(0.10),
    divider: white(0.12),
    field: white(0.08),
    selected: white(0.92),
    on_selected: Color::hex(0x0b0f0d),
    card: Color(0.06, 0.08, 0.10, 0.82),
    card_focus: Color(0.15, 0.19, 0.22, 0.92),
    row_focus: Color(0.15, 0.19, 0.22, 0.92),
    focus_text: Color::hex(0xffffff),
    focus_body: Color::hex(0xd6e0db),
    ring: white(0.92),
    panel_top: Color::hex(0x1b2429),
    panel_bottom: Color::hex(0x121a1e),
    toast: Color::hex(0x26313a),
    icon_bg: white(0.10),
    raised: white(0.18),
    body: Color::hex(0xdbe3df),
    dim: Color::hex(0xb9c5bf),
    faint: Color::hex(0x7f8d87),
    outline: white(0.14),
    ..GREEN_NORMAL
};

/// Liquid Glass: a see-through floating sidebar over soft colour, cards a
/// little see-through so text stays easy to read.
pub const GLASS: Theme = Theme {
    id: "glass",
    name: "Liquid Glass",
    look: Look {
        family: Family::Inter,
        card_radius: 30.0,
        icon_radius: 24.0,
        row_radius: 24.0,
        sidebar_inset: 20.0,
        sidebar_radius: 40.0,
        lift: 8.0,
        mark: false,
        card_ring: true,
        blobs: true,
    },
    normal: GLASS_NORMAL,
    oled: Palette {
        sidebar: BLACK,
        divider: Color::hex(0x1c1e23),
        field: BLACK,
        card: BLACK,
        card_focus: Color::hex(0x0b0d0e),
        row_focus: Color::hex(0x0b0d0e),
        panel_top: BLACK,
        panel_bottom: BLACK,
        toast: BLACK,
        icon_bg: Color::hex(0x0c0d10),
        raised: Color::hex(0x16181b),
        bg_top: BLACK,
        bg_bottom: BLACK,
        outline: Color::hex(0x2a2d34),
        ..GLASS_NORMAL
    },
};

const MATERIAL_NORMAL: Palette = Palette {
    bg_top: Color::hex(0x0f1411),
    bg_bottom: Color::hex(0x0f1411),
    sidebar: Color::hex(0x18201b),
    divider: Color::hex(0x222b25),
    field: Color::hex(0x222b25),
    selected: Color::hex(0x2c4a37),
    on_selected: Color::hex(0xc3f5d4),
    card: Color::hex(0x1a211d),
    card_focus: Color::hex(0x2c4a37),
    row_focus: Color::hex(0x2c4a37),
    focus_text: Color::hex(0xd6f7e1),
    focus_body: Color::hex(0xb8e3c6),
    ring: Color::hex(0x8fd6a8),
    panel_top: Color::hex(0x1d2621),
    panel_bottom: Color::hex(0x161c18),
    toast: Color::hex(0x2a342e),
    icon_bg: Color::hex(0x26302a),
    raised: Color::hex(0x26302a),
    text: Color::hex(0xe6ece7),
    body: Color::hex(0xd0d9d3),
    dim: Color::hex(0xa8b5ad),
    faint: Color::hex(0x8b9a90),
    ..GREEN_NORMAL
};

/// Material, in the manner of Google TV: tinted surfaces, round corners,
/// focus shown by a green fill that grows.
pub const MATERIAL: Theme = Theme {
    id: "material",
    name: "Material",
    look: Look {
        family: Family::PlusJakartaSans,
        card_radius: 28.0,
        icon_radius: 36.0,
        row_radius: 24.0,
        sidebar_inset: 16.0,
        sidebar_radius: 32.0,
        lift: 8.0,
        mark: false,
        card_ring: false,
        blobs: false,
    },
    normal: MATERIAL_NORMAL,
    oled: Palette {
        bg_top: BLACK,
        bg_bottom: BLACK,
        sidebar: BLACK,
        field: BLACK,
        selected: Color::hex(0x1c3326),
        card: BLACK,
        card_focus: Color::hex(0x1c3326),
        row_focus: Color::hex(0x1c3326),
        panel_top: BLACK,
        panel_bottom: BLACK,
        toast: BLACK,
        icon_bg: Color::hex(0x0c0f0d),
        raised: Color::hex(0x141a16),
        outline: Color::hex(0x1f2a23),
        ..MATERIAL_NORMAL
    },
};

const MONO_NORMAL: Palette = Palette {
    bg_top: BLACK,
    bg_bottom: BLACK,
    sidebar: BLACK,
    divider: Color::hex(0x262626),
    field: Color::hex(0x0d0d0d),
    selected: Color::hex(0xf2f2f2),
    on_selected: BLACK,
    card: Color::hex(0x050505),
    card_focus: Color::hex(0xf2f2f2),
    row_focus: Color::hex(0x1c1c1c),
    focus_text: BLACK,
    focus_body: Color::hex(0x333333),
    ring: Color::hex(0xf2f2f2),
    panel_top: Color::hex(0x0a0a0a),
    panel_bottom: Color::hex(0x050505),
    toast: Color::hex(0x141414),
    icon_bg: Color::hex(0x141414),
    raised: Color::hex(0x1a1a1a),
    text: Color::hex(0xf2f2f2),
    body: Color::hex(0xcfcfcf),
    dim: Color::hex(0x9a9a9a),
    faint: Color::hex(0x8a8a8a),
    accent: Color::hex(0xff3b30),
    on_accent: Color::hex(0xffffff),
    outline: Color::hex(0x2a2a2a),
    ..GREEN_NORMAL
};

/// Mono, after Nothing: black and white, a monospaced face, a red accent,
/// and the focused card turned inside out.
pub const MONO: Theme = Theme {
    id: "mono",
    name: "Mono",
    look: Look {
        family: Family::SpaceMono,
        card_radius: 10.0,
        icon_radius: 10.0,
        row_radius: 8.0,
        sidebar_inset: 0.0,
        sidebar_radius: 0.0,
        lift: 0.0,
        mark: false,
        card_ring: false,
        blobs: false,
    },
    normal: MONO_NORMAL,
    oled: Palette {
        field: BLACK,
        card: BLACK,
        row_focus: Color::hex(0x111111),
        panel_top: BLACK,
        panel_bottom: BLACK,
        toast: BLACK,
        ..MONO_NORMAL
    },
};

/// The first one is the default.
pub const THEMES: &[Theme] = &[GREEN, GLASS, MATERIAL, MONO];

pub fn by_id(id: Option<&str>) -> &'static Theme {
    THEMES
        .iter()
        .find(|t| Some(t.id) == id)
        .unwrap_or(&THEMES[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_style_is_found_by_its_id_and_unknown_falls_back() {
        for t in THEMES {
            assert_eq!(by_id(Some(t.id)).id, t.id);
            assert!(!t.name.is_empty());
        }
        let mut ids: Vec<_> = THEMES.iter().map(|t| t.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), THEMES.len());
        assert_eq!(by_id(Some("gone")).id, "green");
        assert_eq!(by_id(None).id, "green");
    }

    #[test]
    fn oled_never_shows_a_see_through_or_lit_background() {
        for t in THEMES {
            let p = t.oled;
            assert_eq!((p.bg_top, p.bg_bottom), (BLACK, BLACK), "{}", t.id);
            assert_eq!(p.sidebar, BLACK, "{}", t.id);
            assert_eq!(p.card, BLACK, "{}", t.id);
        }
    }
}
