//! Colour themes: popular editor and terminal palettes, mapped onto
//! Sideporch's colour tokens.
//!
//! The stylesheet refers to tokens (`--floor`, `--night` and so on) instead
//! of fixed colours, and each theme sets them for light and dark mode. People
//! pick a theme and whether it follows their system's light or dark mode or
//! stays on one; admins pick the default. Themes that only exist in one mode
//! stay in it.

use std::{fmt::Write as _, sync::LazyLock};

use rusqlite::Connection;

use crate::{
    error::{AppError, AppResult},
    store,
};

/// Values for every colour token.
///
/// - `floor`, `floor_2`, `floor_3`: the sidebar, its hover and its selected
///   item, with light text on all three. `floor` is also what shows around
///   the panels of a page.
/// - `accent`: links, focus and primary buttons, which take `white` text in
///   light mode and `night` text in dark mode.
/// - `haint`, `haint_2`: secondary and primary text on the sidebar and in
///   dark mode, and `haint_2` for highlights in light mode.
/// - `lamp`: unread dots and markers, and focus on the sidebar.
/// - `ink`, `muted`, `line`, `screen`, `white`: light mode's text, secondary
///   text, borders, subtle surfaces and background.
/// - `night`, `night_2`, `night_line`: dark mode's background, surfaces and
///   borders.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub floor: &'static str,
    pub floor_2: &'static str,
    pub floor_3: &'static str,
    pub accent: &'static str,
    pub haint: &'static str,
    pub haint_2: &'static str,
    pub lamp: &'static str,
    pub ink: &'static str,
    pub muted: &'static str,
    pub line: &'static str,
    pub screen: &'static str,
    pub white: &'static str,
    pub night: &'static str,
    pub night_2: &'static str,
    pub night_line: &'static str,
}

impl Palette {
    const fn tokens(&self) -> [(&'static str, &'static str); 15] {
        [
            ("floor", self.floor),
            ("floor-2", self.floor_2),
            ("floor-3", self.floor_3),
            ("accent", self.accent),
            ("haint", self.haint),
            ("haint-2", self.haint_2),
            ("lamp", self.lamp),
            ("ink", self.ink),
            ("muted", self.muted),
            ("line", self.line),
            ("screen", self.screen),
            ("white", self.white),
            ("night", self.night),
            ("night-2", self.night_2),
            ("night-line", self.night_line),
        ]
    }
}

#[derive(Debug)]
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub light: Option<Palette>,
    pub dark: Option<Palette>,
}

/// A palette in the order of the tokens. Without an accent of its own, a
/// light palette uses its `floor_3` and a dark one its `haint`; give one
/// where that wouldn't read well as text (the tests check).
macro_rules! palette {
    (light $floor:literal, $floor_2:literal, $floor_3:literal, $($rest:tt)*) => {
        palette!(accent $floor_3, $floor, $floor_2, $floor_3, $($rest)*)
    };
    (dark $floor:literal, $floor_2:literal, $floor_3:literal, $haint:literal, $($rest:tt)*) => {
        palette!(accent $haint, $floor, $floor_2, $floor_3, $haint, $($rest)*)
    };
    (accent $accent:literal, $floor:literal, $floor_2:literal, $floor_3:literal, $haint:literal,
     $haint_2:literal, $lamp:literal, $ink:literal, $muted:literal, $line:literal,
     $screen:literal, $white:literal, $night:literal, $night_2:literal, $night_line:literal) => {
        Palette {
            floor: $floor,
            floor_2: $floor_2,
            floor_3: $floor_3,
            accent: $accent,
            haint: $haint,
            haint_2: $haint_2,
            lamp: $lamp,
            ink: $ink,
            muted: $muted,
            line: $line,
            screen: $screen,
            white: $white,
            night: $night,
            night_2: $night_2,
            night_line: $night_line,
        }
    };
}

pub const DEFAULT_THEME: &str = "sideporch";

/// Sideporch's own palette, the default.
const SIDEPORCH: Theme = Theme {
    id: "sideporch",
    name: "Sideporch",
    light: Some(palette!(
        light "#1F3A3B", "#2C4B4B", "#1C6E66", "#A9BFBC", "#E3EEEA", "#F5C04A", "#1D2928", "#5B6764",
        "#E6E3DA", "#F6F4EE", "#FFFEFC", "#172123", "#202C2E", "#2C3A3C"
    )),
    dark: Some(palette!(
        accent "#8AD3C4", "#0E1719", "#1C292B", "#235C57", "#A5B5B3", "#E8EDE9", "#F5C04A", "#1D2928", "#5B6764",
        "#E6E3DA", "#F6F4EE", "#FFFEFC", "#172123", "#202C2E", "#2C3A3C"
    )),
};

pub const THEMES: &[Theme] = &[
    SIDEPORCH,
    Theme {
        id: "github",
        name: "GitHub",
        light: Some(palette!(
            light "#24292F", "#32383F", "#0969DA", "#C9D1D9", "#DDF4FF", "#D29922", "#1F2328", "#59636E",
            "#D1D9E0", "#F6F8FA", "#FFFFFF", "#0D1117", "#151B23", "#3D444D"
        )),
        dark: Some(palette!(
            dark "#010409", "#151B23", "#1F6FEB", "#9198A1", "#F0F6FC", "#D29922", "#1F2328", "#59636E",
            "#D1D9E0", "#F6F8FA", "#F0F6FC", "#0D1117", "#151B23", "#3D444D"
        )),
    },
    Theme {
        id: "aubergine",
        name: "Aubergine",
        light: Some(palette!(
            light "#3F0E40", "#521653", "#1164A3", "#CFC3CF", "#E8F5FA", "#CD2553", "#1D1C1D", "#616061",
            "#DDDDDD", "#F8F8F8", "#FFFFFF", "#1A1D21", "#222529", "#35373B"
        )),
        dark: Some(palette!(
            dark "#19171D", "#27242C", "#1164A3", "#ABABAD", "#D1D2D3", "#CD2553", "#1D1C1D", "#616061",
            "#DDDDDD", "#F8F8F8", "#D1D2D3", "#1A1D21", "#222529", "#35373B"
        )),
    },
    Theme {
        id: "solarized",
        name: "Solarized",
        light: Some(palette!(
            accent "#1D6BA2", "#073642", "#0B4452", "#268BD2", "#93A1A1", "#EEE8D5", "#B58900", "#073642", "#586E75",
            "#E4DDC8", "#EEE8D5", "#FDF6E3", "#002B36", "#073642", "#0E4B59"
        )),
        dark: Some(palette!(
            dark "#00212B", "#073642", "#268BD2", "#93A1A1", "#EEE8D5", "#B58900", "#073642", "#586E75",
            "#E4DDC8", "#EEE8D5", "#FDF6E3", "#002B36", "#073642", "#0E4B59"
        )),
    },
    Theme {
        id: "gruvbox",
        name: "Gruvbox",
        light: Some(palette!(
            accent "#396D70", "#3C3836", "#504945", "#458588", "#D5C4A1", "#EBDBB2", "#D79921", "#3C3836", "#7C6F64",
            "#D5C4A1", "#F2E5BC", "#FBF1C7", "#282828", "#32302F", "#504945"
        )),
        dark: Some(palette!(
            dark "#1D2021", "#32302F", "#458588", "#A89984", "#EBDBB2", "#FABD2F", "#3C3836", "#7C6F64",
            "#D5C4A1", "#F2E5BC", "#FBF1C7", "#282828", "#32302F", "#504945"
        )),
    },
    Theme {
        id: "catppuccin",
        name: "Catppuccin",
        light: Some(palette!(
            accent "#8533EF", "#1E1E2E", "#313244", "#8839EF", "#BAC2DE", "#E6E9EF", "#FE640B", "#4C4F69", "#6C6F85",
            "#CCD0DA", "#E6E9EF", "#EFF1F5", "#1E1E2E", "#313244", "#45475A"
        )),
        dark: Some(palette!(
            dark "#11111B", "#181825", "#45475A", "#A6ADC8", "#CDD6F4", "#F9E2AF", "#4C4F69", "#6C6F85",
            "#CCD0DA", "#E6E9EF", "#CDD6F4", "#1E1E2E", "#313244", "#45475A"
        )),
    },
    Theme {
        id: "rose-pine",
        name: "Rosé Pine",
        light: Some(palette!(
            accent "#7D649A", "#26233A", "#393552", "#907AA9", "#908CAA", "#F2E9E1", "#EA9D34", "#575279", "#797593",
            "#DFDAD9", "#FFFAF3", "#FAF4ED", "#191724", "#1F1D2E", "#403D52"
        )),
        dark: Some(palette!(
            dark "#1F1D2E", "#26233A", "#524F67", "#908CAA", "#E0DEF4", "#F6C177", "#575279", "#797593",
            "#DFDAD9", "#FFFAF3", "#E0DEF4", "#191724", "#1F1D2E", "#403D52"
        )),
    },
    Theme {
        id: "nord",
        name: "Nord",
        light: Some(palette!(
            accent "#4A698F", "#2E3440", "#3B4252", "#5E81AC", "#D8DEE9", "#E5E9F0", "#D08770", "#2E3440", "#4C566A",
            "#D8DEE9", "#E5E9F0", "#ECEFF4", "#2E3440", "#3B4252", "#434C5E"
        )),
        dark: Some(palette!(
            dark "#242933", "#3B4252", "#5E81AC", "#D8DEE9", "#ECEFF4", "#EBCB8B", "#2E3440", "#4C566A",
            "#D8DEE9", "#E5E9F0", "#ECEFF4", "#2E3440", "#3B4252", "#434C5E"
        )),
    },
    Theme {
        id: "one",
        name: "One",
        light: Some(palette!(
            accent "#1E60F0", "#282C34", "#2C313A", "#4078F2", "#ABB2BF", "#E5E5E6", "#C18401", "#383A42", "#696C77",
            "#DBDBDC", "#F0F0F1", "#FAFAFA", "#282C34", "#2C313A", "#3E4451"
        )),
        dark: Some(palette!(
            dark "#21252B", "#2C313A", "#3E4451", "#ABB2BF", "#D7DAE0", "#E5C07B", "#383A42", "#696C77",
            "#DBDBDC", "#F0F0F1", "#D7DAE0", "#282C34", "#2C313A", "#3E4451"
        )),
    },
    Theme {
        id: "everforest",
        name: "Everforest",
        light: Some(palette!(
            accent "#26795A", "#2D353B", "#343F44", "#35A77C", "#D3C6AA", "#EFEBD4", "#DFA000", "#5C6A72", "#829181",
            "#E0DCC7", "#F4F0D9", "#FDF6E3", "#2D353B", "#343F44", "#475258"
        )),
        dark: Some(palette!(
            dark "#232A2E", "#343F44", "#4F5B58", "#9DA9A0", "#D3C6AA", "#DBBC7F", "#5C6A72", "#829181",
            "#E0DCC7", "#F4F0D9", "#D3C6AA", "#2D353B", "#343F44", "#475258"
        )),
    },
    Theme {
        id: "tokyo-night",
        name: "Tokyo Night",
        light: Some(palette!(
            accent "#1664CE", "#1A1B26", "#24283B", "#2E7DE9", "#A9B1D6", "#E1E2E7", "#8C6C3E", "#3760BF", "#6172B0",
            "#C4C8DA", "#E9E9ED", "#F4F4F7", "#1A1B26", "#24283B", "#414868"
        )),
        dark: Some(palette!(
            dark "#16161E", "#1F2335", "#3D59A1", "#A9B1D6", "#C0CAF5", "#E0AF68", "#3760BF", "#6172B0",
            "#C4C8DA", "#E9E9ED", "#C0CAF5", "#1A1B26", "#24283B", "#414868"
        )),
    },
    Theme {
        id: "ayu",
        name: "Ayu",
        light: Some(palette!(
            accent "#AB5819", "#1F2430", "#242936", "#E07A2E", "#CCCAC2", "#F3F4F5", "#F2AE49", "#5C6166", "#787B80",
            "#E7E8E9", "#F3F4F5", "#FCFCFC", "#1F2430", "#242936", "#33415E"
        )),
        dark: Some(palette!(
            dark "#1A1F29", "#242936", "#33415E", "#8A9199", "#CCCAC2", "#FFCC66", "#5C6166", "#787B80",
            "#E7E8E9", "#F3F4F5", "#CCCAC2", "#1F2430", "#242936", "#33415E"
        )),
    },
    Theme {
        id: "tomorrow",
        name: "Tomorrow",
        light: Some(palette!(
            accent "#3F6CA7", "#1D1F21", "#282A2E", "#4271AE", "#C5C8C6", "#EFEFEF", "#EAB700", "#4D4D4C", "#6E706C",
            "#D6D6D6", "#EFEFEF", "#FFFFFF", "#1D1F21", "#282A2E", "#373B41"
        )),
        dark: Some(palette!(
            dark "#161719", "#282A2E", "#4271AE", "#B4B7B4", "#C5C8C6", "#F0C674", "#4D4D4C", "#6E706C",
            "#D6D6D6", "#EFEFEF", "#C5C8C6", "#1D1F21", "#282A2E", "#373B41"
        )),
    },
    Theme {
        id: "material",
        name: "Material",
        light: Some(palette!(
            accent "#4C6FA9", "#263238", "#2E3C43", "#6182B8", "#B0BEC5", "#ECEFF1", "#F6A434", "#37474F", "#546E7A",
            "#E7EAEC", "#F5F5F5", "#FAFAFA", "#292D3E", "#32374D", "#4E5579"
        )),
        dark: Some(palette!(
            dark "#202331", "#292D3E", "#7E57C2", "#A6ACCD", "#D0D2E8", "#FFCB6B", "#37474F", "#546E7A",
            "#E7EAEC", "#F5F5F5", "#EEFFFF", "#292D3E", "#32374D", "#4E5579"
        )),
    },
    Theme {
        id: "high-contrast",
        name: "High contrast",
        light: Some(palette!(
            light "#000000", "#1A1A1A", "#0000CC", "#FFFFFF", "#FFFFFF", "#FFD700", "#000000", "#333333",
            "#595959", "#F0F0F0", "#FFFFFF", "#000000", "#121212", "#8A8A8A"
        )),
        dark: Some(palette!(
            dark "#000000", "#1A1A1A", "#3333FF", "#FFFFFF", "#FFFFFF", "#FFD700", "#000000", "#333333",
            "#595959", "#F0F0F0", "#FFFFFF", "#000000", "#121212", "#8A8A8A"
        )),
    },
    Theme {
        id: "paper",
        name: "Paper",
        light: Some(palette!(
            light "#3B342C", "#4A4238", "#8B5E34", "#D9CDB8", "#F1E9DA", "#C8872B", "#2B2620", "#6E6456",
            "#E3D9C6", "#F3ECDF", "#FBF7EF", "#221E19", "#2C2721", "#463E33"
        )),
        dark: None,
    },
    Theme {
        id: "dracula",
        name: "Dracula",
        light: None,
        dark: Some(palette!(
            dark "#21222C", "#343746", "#6272A4", "#BD93F9", "#F8F8F2", "#FF79C6", "#282A36", "#6272A4",
            "#44475A", "#313341", "#F8F8F2", "#282A36", "#313341", "#44475A"
        )),
    },
    Theme {
        id: "monokai",
        name: "Monokai",
        light: None,
        dark: Some(palette!(
            dark "#1E1F1C", "#3E3D32", "#75715E", "#CFCFC2", "#F8F8F2", "#E6DB74", "#272822", "#75715E",
            "#49483E", "#3E3D32", "#F8F8F2", "#272822", "#2F302A", "#49483E"
        )),
    },
    Theme {
        id: "kanagawa",
        name: "Kanagawa",
        light: None,
        dark: Some(palette!(
            dark "#16161D", "#2A2A37", "#2D4F67", "#C8C093", "#DCD7BA", "#E6C384", "#1F1F28", "#727169",
            "#363646", "#2A2A37", "#DCD7BA", "#1F1F28", "#2A2A37", "#363646"
        )),
    },
    Theme {
        id: "night-owl",
        name: "Night Owl",
        light: None,
        dark: Some(palette!(
            dark "#010E1A", "#0B2942", "#1D3B53", "#82AAFF", "#D6DEEB", "#ECC48D", "#011627", "#5F7E97",
            "#1D3B53", "#0B2942", "#D6DEEB", "#011627", "#0B2942", "#1D3B53"
        )),
    },
];

pub fn find(id: &str) -> Option<&'static Theme> {
    THEMES.iter().find(|theme| theme.id == id)
}

/// Whether a theme follows the system's light or dark mode, or stays on one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// A theme and appearance, as a page applies them.
#[derive(Debug, Clone, Copy)]
pub struct Choice {
    pub theme: &'static Theme,
    pub appearance: Appearance,
}

impl Default for Choice {
    fn default() -> Self {
        Self::resolve("", "", DEFAULT_THEME, "system")
    }
}

impl Choice {
    /// A person's choice, falling back to the instance's defaults, and
    /// kept to the modes the theme has.
    pub fn resolve(
        theme: &str,
        appearance: &str,
        default_theme: &str,
        default_appearance: &str,
    ) -> Self {
        let chosen = find(theme)
            .or_else(|| find(default_theme))
            .unwrap_or(&SIDEPORCH);
        let appearance = Appearance::parse(appearance)
            .or_else(|| Appearance::parse(default_appearance))
            .unwrap_or_default();
        let appearance = match (chosen.light, chosen.dark) {
            (None, _) => Appearance::Dark,
            (_, None) => Appearance::Light,
            _ => appearance,
        };
        Self {
            theme: chosen,
            appearance,
        }
    }

    /// Whether the page starts in dark mode; with `System`, a script in the
    /// page head follows the system instead.
    pub fn dark(&self) -> bool {
        self.appearance == Appearance::Dark
    }

    /// The sidebar's colour in light and in dark mode, which phones and
    /// installed apps also use for the bar around the page. `None` for a
    /// mode this choice never shows.
    pub fn floors(&self) -> (Option<&'static str>, Option<&'static str>) {
        let floor = |palette: Option<Palette>| palette.map(|palette| palette.floor);
        match self.appearance {
            Appearance::System => (floor(self.theme.light), floor(self.theme.dark)),
            Appearance::Light => (floor(self.theme.light), None),
            Appearance::Dark => (None, floor(self.theme.dark)),
        }
    }
}

const THEME_SETTING: &str = "appearance.theme";
const APPEARANCE_SETTING: &str = "appearance.mode";

/// The instance's default theme and appearance.
pub fn defaults(conn: &Connection) -> AppResult<(String, String)> {
    Ok((
        store::setting(conn, THEME_SETTING)?.unwrap_or_else(|| DEFAULT_THEME.to_owned()),
        store::setting(conn, APPEARANCE_SETTING)?.unwrap_or_else(|| "system".to_owned()),
    ))
}

pub fn validate(theme: &str, appearance: &str) -> AppResult<()> {
    if !theme.is_empty() && find(theme).is_none() {
        return Err(AppError::bad_request("Pick one of the themes."));
    }
    if !appearance.is_empty() && Appearance::parse(appearance).is_none() {
        return Err(AppError::bad_request("Pick system, light or dark."));
    }
    Ok(())
}

pub fn set_defaults(conn: &Connection, theme: &str, appearance: &str) -> AppResult<()> {
    validate(theme, appearance)?;
    store::set_setting(conn, THEME_SETTING, theme)?;
    store::set_setting(conn, APPEARANCE_SETTING, appearance)
}

fn declarations(palette: &Palette) -> String {
    palette
        .tokens()
        .iter()
        .fold(String::new(), |mut css, (name, value)| {
            // Writing to a String cannot fail.
            let _ = write!(css, "--{name}:{value};");
            css
        })
}

/// Every theme's tokens, with Sideporch's as the fallback.
pub static CSS: LazyLock<String> = LazyLock::new(|| {
    let mut css = String::new();
    for (index, theme) in THEMES.iter().enumerate() {
        let (light, dark) = match (theme.light, theme.dark) {
            (Some(light), Some(dark)) => (light, dark),
            (Some(only), None) | (None, Some(only)) => (only, only),
            (None, None) => continue,
        };
        let fallback = if index == 0 { ":root," } else { "" };
        let _ = writeln!(
            css,
            "{fallback}[data-theme=\"{id}\"]{{{light}}}\n{dark_root}[data-theme=\"{id}\"].dark{{{dark}}}",
            id = theme.id,
            light = declarations(&light),
            dark = declarations(&dark),
            dark_root = if index == 0 { ":root.dark," } else { "" },
        );
    }
    css
});

/// Changes with the themes, for cache-busting their stylesheet.
pub static VERSION: LazyLock<String> = LazyLock::new(|| {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    CSS.hash(&mut hasher);
    format!("{:x}", hasher.finish())
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_choices_within_what_themes_offer() {
        let choice = Choice::resolve("dracula", "light", DEFAULT_THEME, "system");
        assert_eq!(
            (choice.theme.id, choice.appearance),
            ("dracula", Appearance::Dark)
        );
        let choice = Choice::resolve("", "", "nord", "dark");
        assert_eq!(
            (choice.theme.id, choice.appearance),
            ("nord", Appearance::Dark)
        );
        let choice = Choice::resolve("nope", "", "also-nope", "");
        assert_eq!(
            (choice.theme.id, choice.appearance),
            ("sideporch", Appearance::System)
        );
        assert!(CSS.contains(r#"[data-theme="dracula"].dark{--floor:#21222C;"#));
        assert!(CSS.starts_with(":root,[data-theme=\"sideporch\"]"));
        assert_eq!(THEMES.len(), 20);
    }

    #[test]
    fn the_bar_around_the_page_follows_the_mode() {
        let floors = |appearance| Choice::resolve("sideporch", appearance, "", "").floors();
        assert_eq!(floors("system"), (Some("#1F3A3B"), Some("#0E1719")));
        assert_eq!(floors("light"), (Some("#1F3A3B"), None));
        assert_eq!(floors("dark"), (None, Some("#0E1719")));
    }

    type Rgb = [f64; 3];

    fn rgb(hex: &str) -> Rgb {
        let channel = |at: usize| {
            let digits: String = hex.chars().skip(at).take(2).collect();
            f64::from(u8::from_str_radix(&digits, 16).unwrap()) / 255.0
        };
        [channel(1), channel(3), channel(5)]
    }

    /// `top` at some opacity over `under`, as in `bg-ink/5`.
    fn over(top: &str, opacity: f64, under: Rgb) -> Rgb {
        let mut mixed = rgb(top);
        for (channel, below) in mixed.iter_mut().zip(under) {
            *channel = channel.mul_add(opacity, below * (1.0 - opacity));
        }
        mixed
    }

    /// WCAG 2's contrast ratio.
    fn contrast(text: Rgb, background: Rgb) -> f64 {
        let luminance = |color: Rgb| {
            let [red, green, blue] = color.map(|channel| {
                if channel <= 0.04045 {
                    channel / 12.92
                } else {
                    ((channel + 0.055) / 1.055).powf(2.4)
                }
            });
            0.0722f64.mul_add(blue, 0.2126f64.mul_add(red, 0.7152 * green))
        };
        let (a, b) = (luminance(text) + 0.05, luminance(background) + 0.05);
        a.max(b) / a.min(b)
    }

    fn assert_readable(theme: &str, pairs: &[(&str, &str, Rgb)]) {
        for (what, text, background) in pairs {
            let ratio = contrast(rgb(text), *background);
            assert!(ratio >= 4.5, "{theme}: {what} is {ratio:.2}:1, below AA");
        }
    }

    /// Every place the default theme puts text meets WCAG AA (4.5:1).
    #[test]
    fn the_default_theme_is_readable() {
        let theme = find(DEFAULT_THEME).unwrap();
        let light = theme.light.unwrap();
        let dark = theme.dark.unwrap();
        for p in [light, dark] {
            assert_readable(
                "sidebar",
                &[
                    ("text", p.haint_2, rgb(p.floor)),
                    ("secondary text", p.haint, rgb(p.floor)),
                    ("text on a hovered item", p.haint_2, rgb(p.floor_2)),
                    ("search placeholder", p.haint, rgb(p.floor_2)),
                    ("the selected item", p.white, rgb(p.floor_3)),
                    ("buttons in notes", p.floor, rgb(p.lamp)),
                ],
            );
        }
        let (white, screen) = (rgb(light.white), rgb(light.screen));
        assert_readable(
            "light",
            &[
                ("text", light.ink, white),
                ("text on a card", light.ink, screen),
                ("secondary text", light.muted, white),
                ("secondary text on a card", light.muted, screen),
                ("links", light.accent, white),
                ("links on a card", light.accent, screen),
                ("links on a pin", light.accent, over(light.lamp, 0.1, white)),
                ("primary buttons", light.white, rgb(light.accent)),
                ("quiet buttons", light.ink, over(light.ink, 0.1, screen)),
                ("search matches", light.ink, over(light.lamp, 0.45, screen)),
                ("badges", light.floor, rgb(light.haint_2)),
                ("poll results", light.ink, rgb(light.haint_2)),
            ],
        );
        let (night, card) = (rgb(dark.night), rgb(dark.night_2));
        assert_readable(
            "dark",
            &[
                ("text", dark.haint_2, night),
                ("text on a card", dark.haint_2, card),
                ("secondary text", dark.haint, night),
                ("secondary text on a card", dark.haint, card),
                ("links", dark.accent, night),
                ("links on a card", dark.accent, card),
                ("links on a pin", dark.accent, over(dark.lamp, 0.1, night)),
                ("primary buttons", dark.night, rgb(dark.accent)),
                (
                    "quiet buttons",
                    dark.haint_2,
                    over(dark.haint_2, 0.15, card),
                ),
                ("search matches", dark.haint_2, over(dark.lamp, 0.3, card)),
                ("badges", dark.haint_2, rgb(dark.floor_2)),
                ("poll results", dark.haint_2, over(dark.floor_3, 0.6, night)),
            ],
        );
        // Focus outlines and unread dots need 3:1 against what's beside them.
        for (mark, beside) in [
            (light.accent, white),
            (light.accent, screen),
            (light.lamp, rgb(light.floor)),
            (light.lamp, rgb(light.floor_3)),
            (dark.accent, night),
            (dark.accent, card),
            (dark.lamp, rgb(dark.floor)),
        ] {
            assert!(contrast(rgb(mark), beside) >= 3.0, "{mark} is hard to see");
        }
    }

    /// Popular palettes keep their own colours, some softer than AA, but
    /// text, links, buttons and the sidebar are readable in all of them.
    #[test]
    fn every_theme_has_readable_text_and_links() {
        for theme in THEMES {
            if let Some(p) = &theme.light {
                assert_readable(
                    theme.id,
                    &[
                        ("text", p.ink, rgb(p.white)),
                        ("links", p.accent, rgb(p.white)),
                        ("links on a card", p.accent, rgb(p.screen)),
                        ("sidebar", p.haint_2, rgb(p.floor)),
                    ],
                );
            }
            if let Some(p) = &theme.dark {
                assert_readable(
                    theme.id,
                    &[
                        ("text", p.haint_2, rgb(p.night)),
                        ("links", p.accent, rgb(p.night)),
                        ("sidebar", p.haint_2, rgb(p.floor)),
                    ],
                );
            }
        }
    }
}
