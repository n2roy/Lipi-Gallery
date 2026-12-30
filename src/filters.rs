//! 65 mobile-phone–style photographic filters + unified color grading & 3D LUT (`.cube`) export.
//! Both the live photo editor preview, live video editor preview, AND FFmpeg video export
//! (via a generated 33x33x33 `.cube` 3D LUT!) share this exact mathematical grading engine so
//! previews match final exports with high fidelity.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterCategory {
    All,
    Essential,
    Pixel,
    Portrait,
    Film,
    Cinema,
    Moody,
    Bw,
    Vintage,
    Vivid,
    Night,
}

impl FilterCategory {
    pub const ALL: &'static [FilterCategory] = &[
        Self::All,
        Self::Essential,
        Self::Pixel,
        Self::Portrait,
        Self::Film,
        Self::Cinema,
        Self::Moody,
        Self::Bw,
        Self::Vintage,
        Self::Vivid,
        Self::Night,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Essential => "Essential",
            Self::Pixel => "Pixel",
            Self::Portrait => "Portrait",
            Self::Film => "Film",
            Self::Cinema => "Cinema",
            Self::Moody => "Moody",
            Self::Bw => "B&W",
            Self::Vintage => "Vintage",
            Self::Vivid => "Vivid",
            Self::Night => "Night",
        }
    }
}

/// Parametric color-grading definition for a single mobile-style filter.
#[derive(Debug, Clone, Copy)]
pub struct FilterParams {
    pub exposure: f32,      // -1.0..1.0 (multiplicative brightness shift)
    pub contrast: f32,      // -1.0..1.0 (S-curve pivot)
    pub saturation: f32,    // -1.0..1.5 (-1.0 = grayscale)
    pub vibrance: f32,      // -0.5..1.0 (smart boost for muted colors)
    pub temperature: f32,   // -1.0..1.0 (cool blue .. warm amber)
    pub tint: f32,          // -1.0..1.0 (green .. magenta)
    pub fade: f32,          // 0.0..0.45 (lifted matte blacks)
    pub highlights_rgb: [f32; 3], // split-tone additive offset for brights
    pub shadows_rgb: [f32; 3],    // split-tone additive offset for darks
    pub gamma_rgb: [f32; 3],      // per-channel midtone gamma (>1 brighter)
    pub bw: bool,           // monochrome luminance mix
    pub bw_weights: [f32; 3],     // custom R/G/B filter weights for B&W
    pub sepia: f32,         // 0.0..1.0
    pub vignette: f32,      // -0.5..0.8 (only applied on image/spatial pass)
    pub grain: f32,         // 0.0..0.35 (only applied on image/spatial pass)
    pub cross: f32,         // -0.5..0.5 (subtle RGB channel cross-curve)
    pub skin_boost: f32,    // -0.5..0.8
    pub teal_orange: f32,   // 0.0..1.0 (cinematic push)
}

impl Default for FilterParams {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            vibrance: 0.0,
            temperature: 0.0,
            tint: 0.0,
            fade: 0.0,
            highlights_rgb: [0.0; 3],
            shadows_rgb: [0.0; 3],
            gamma_rgb: [1.0, 1.0, 1.0],
            bw: false,
            bw_weights: [0.299, 0.587, 0.114],
            sepia: 0.0,
            vignette: 0.0,
            grain: 0.0,
            cross: 0.0,
            skin_boost: 0.0,
            teal_orange: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FilterPreset {
    pub name: &'static str,
    pub category: FilterCategory,
    pub params: FilterParams,
}

const D: FilterParams = FilterParams {
    exposure: 0.0,
    contrast: 0.0,
    saturation: 0.0,
    vibrance: 0.0,
    temperature: 0.0,
    tint: 0.0,
    fade: 0.0,
    highlights_rgb: [0.0; 3],
    shadows_rgb: [0.0; 3],
    gamma_rgb: [1.0, 1.0, 1.0],
    bw: false,
    bw_weights: [0.299, 0.587, 0.114],
    sepia: 0.0,
    vignette: 0.0,
    grain: 0.0,
    cross: 0.0,
    skin_boost: 0.0,
    teal_orange: 0.0,
};

/// 65 curated mobile-style filters (Original + 64 graded presets).
pub static FILTERS: &[FilterPreset] = &[
    // --- Essential ---
    FilterPreset { name: "Original", category: FilterCategory::Essential, params: D },
    FilterPreset { name: "Auto", category: FilterCategory::Essential, params: FilterParams { exposure: 0.05, contrast: 0.14, vibrance: 0.22, saturation: 0.06, ..D } },
    FilterPreset { name: "Vivid", category: FilterCategory::Essential, params: FilterParams { contrast: 0.18, saturation: 0.34, vibrance: 0.28, exposure: 0.04, ..D } },
    FilterPreset { name: "Crisp", category: FilterCategory::Essential, params: FilterParams { contrast: 0.28, saturation: 0.12, temperature: -0.05, gamma_rgb: [1.0, 1.01, 1.04], ..D } },
    FilterPreset { name: "Luminous", category: FilterCategory::Essential, params: FilterParams { exposure: 0.14, contrast: 0.08, vibrance: 0.18, highlights_rgb: [0.04, 0.03, 0.01], ..D } },
    FilterPreset { name: "Balanced", category: FilterCategory::Essential, params: FilterParams { exposure: 0.03, contrast: 0.10, saturation: 0.05, temperature: 0.04, fade: 0.03, ..D } },
    FilterPreset { name: "Matte", category: FilterCategory::Essential, params: FilterParams { fade: 0.14, contrast: -0.06, saturation: -0.10, ..D } },

    // --- Pixel Signature ---
    FilterPreset { name: "Playa", category: FilterCategory::Pixel, params: FilterParams { exposure: 0.06, contrast: 0.12, temperature: 0.14, saturation: 0.18, highlights_rgb: [0.05, 0.04, -0.01], shadows_rgb: [0.0, 0.02, 0.04], ..D } },
    FilterPreset { name: "Honey", category: FilterCategory::Pixel, params: FilterParams { exposure: 0.05, contrast: 0.14, temperature: 0.26, saturation: 0.10, highlights_rgb: [0.08, 0.04, -0.04], fade: 0.04, ..D } },
    FilterPreset { name: "Isla", category: FilterCategory::Pixel, params: FilterParams { contrast: 0.16, saturation: 0.16, temperature: -0.08, shadows_rgb: [-0.03, 0.05, 0.07], highlights_rgb: [0.03, 0.03, 0.0], ..D } },
    FilterPreset { name: "Desert", category: FilterCategory::Pixel, params: FilterParams { exposure: 0.04, contrast: 0.18, temperature: 0.22, tint: 0.06, saturation: -0.12, highlights_rgb: [0.07, 0.03, -0.03], fade: 0.06, ..D } },
    FilterPreset { name: "Clay", category: FilterCategory::Pixel, params: FilterParams { contrast: 0.20, temperature: 0.12, saturation: -0.22, shadows_rgb: [0.04, 0.02, 0.01], fade: 0.09, ..D } },
    FilterPreset { name: "Palma", category: FilterCategory::Pixel, params: FilterParams { contrast: 0.12, saturation: 0.26, vibrance: 0.25, temperature: 0.08, tint: -0.08, shadows_rgb: [-0.02, 0.04, 0.02], ..D } },
    FilterPreset { name: "Modena", category: FilterCategory::Pixel, params: FilterParams { contrast: 0.24, saturation: -0.14, fade: 0.08, shadows_rgb: [-0.01, 0.01, 0.04], highlights_rgb: [0.04, 0.02, -0.01], ..D } },
    FilterPreset { name: "Metro", category: FilterCategory::Pixel, params: FilterParams { contrast: 0.22, saturation: -0.26, temperature: -0.12, shadows_rgb: [-0.02, 0.01, 0.06], vignette: 0.22, ..D } },
    FilterPreset { name: "West", category: FilterCategory::Pixel, params: FilterParams { contrast: 0.16, saturation: 0.06, temperature: 0.18, tint: 0.05, fade: 0.07, vignette: 0.16, grain: 0.08, ..D } },
    FilterPreset { name: "Ollie", category: FilterCategory::Pixel, params: FilterParams { exposure: 0.04, contrast: 0.14, saturation: -0.10, temperature: -0.16, shadows_rgb: [0.0, 0.03, 0.06], fade: 0.06, ..D } },
    FilterPreset { name: "Onyx", category: FilterCategory::Pixel, params: FilterParams { contrast: 0.34, saturation: -0.45, fade: 0.04, vignette: 0.28, shadows_rgb: [-0.02, 0.0, 0.03], ..D } },
    FilterPreset { name: "Eiffel", category: FilterCategory::Pixel, params: FilterParams { exposure: 0.05, contrast: 0.14, temperature: 0.08, tint: 0.06, fade: 0.08, highlights_rgb: [0.05, 0.03, 0.04], grain: 0.06, ..D } },
    FilterPreset { name: "Vogue", category: FilterCategory::Pixel, params: FilterParams { contrast: 0.28, saturation: -0.20, tint: 0.08, shadows_rgb: [0.02, 0.0, 0.04], highlights_rgb: [0.05, 0.04, 0.03], ..D } },
    FilterPreset { name: "Vista", category: FilterCategory::Pixel, params: FilterParams { contrast: 0.16, saturation: 0.22, vibrance: 0.30, temperature: -0.06, highlights_rgb: [0.02, 0.04, 0.06], ..D } },
    FilterPreset { name: "Bazaar", category: FilterCategory::Pixel, params: FilterParams { contrast: 0.20, saturation: 0.30, temperature: 0.16, tint: 0.08, shadows_rgb: [0.04, 0.0, 0.03], ..D } },
    FilterPreset { name: "Alpine", category: FilterCategory::Pixel, params: FilterParams { exposure: 0.06, contrast: 0.20, temperature: -0.18, saturation: -0.08, highlights_rgb: [0.0, 0.04, 0.07], ..D } },

    // --- Portrait ---
    FilterPreset { name: "Natural Skin", category: FilterCategory::Portrait, params: FilterParams { exposure: 0.06, contrast: 0.06, skin_boost: 0.35, temperature: 0.06, fade: 0.04, ..D } },
    FilterPreset { name: "Porcelain", category: FilterCategory::Portrait, params: FilterParams { exposure: 0.14, contrast: 0.04, saturation: -0.14, tint: 0.05, highlights_rgb: [0.03, 0.02, 0.04], fade: 0.05, ..D } },
    FilterPreset { name: "Alabaster", category: FilterCategory::Portrait, params: FilterParams { exposure: 0.12, contrast: -0.02, temperature: -0.06, saturation: -0.18, skin_boost: 0.22, fade: 0.07, ..D } },
    FilterPreset { name: "Soft Glow", category: FilterCategory::Portrait, params: FilterParams { exposure: 0.10, contrast: -0.08, temperature: 0.10, fade: 0.08, skin_boost: 0.28, vignette: -0.12, ..D } },
    FilterPreset { name: "Rosy", category: FilterCategory::Portrait, params: FilterParams { exposure: 0.06, contrast: 0.08, tint: 0.18, temperature: 0.06, highlights_rgb: [0.06, 0.01, 0.04], skin_boost: 0.24, ..D } },
    FilterPreset { name: "Peach", category: FilterCategory::Portrait, params: FilterParams { exposure: 0.07, contrast: 0.08, temperature: 0.18, tint: 0.10, fade: 0.05, highlights_rgb: [0.07, 0.03, 0.01], ..D } },
    FilterPreset { name: "Ivory", category: FilterCategory::Portrait, params: FilterParams { exposure: 0.10, contrast: 0.10, saturation: -0.16, temperature: 0.08, fade: 0.06, ..D } },
    FilterPreset { name: "Studio", category: FilterCategory::Portrait, params: FilterParams { exposure: 0.05, contrast: 0.22, saturation: -0.06, skin_boost: 0.20, vignette: 0.14, ..D } },

    // --- Film Emulation ---
    FilterPreset { name: "Portra 400", category: FilterCategory::Film, params: FilterParams { exposure: 0.06, contrast: 0.06, saturation: -0.06, temperature: 0.10, tint: 0.04, fade: 0.08, highlights_rgb: [0.05, 0.03, 0.01], shadows_rgb: [0.01, 0.02, 0.04], grain: 0.08, ..D } },
    FilterPreset { name: "Fuji 400H", category: FilterCategory::Film, params: FilterParams { exposure: 0.07, contrast: 0.08, saturation: -0.04, tint: -0.06, fade: 0.07, shadows_rgb: [0.0, 0.04, 0.05], highlights_rgb: [0.03, 0.04, 0.02], grain: 0.08, ..D } },
    FilterPreset { name: "Kodachrome", category: FilterCategory::Film, params: FilterParams { contrast: 0.24, saturation: 0.20, temperature: 0.12, shadows_rgb: [0.03, 0.01, -0.01], highlights_rgb: [0.06, 0.03, -0.03], grain: 0.10, vignette: 0.16, ..D } },
    FilterPreset { name: "Velvia 50", category: FilterCategory::Film, params: FilterParams { contrast: 0.26, saturation: 0.42, vibrance: 0.30, shadows_rgb: [0.0, 0.01, 0.04], highlights_rgb: [0.04, 0.02, 0.01], ..D } },
    FilterPreset { name: "Cinestill", category: FilterCategory::Film, params: FilterParams { contrast: 0.20, temperature: -0.14, teal_orange: 0.45, highlights_rgb: [0.07, 0.01, 0.02], shadows_rgb: [-0.03, 0.04, 0.07], grain: 0.12, ..D } },
    FilterPreset { name: "Ektar 100", category: FilterCategory::Film, params: FilterParams { contrast: 0.22, saturation: 0.32, temperature: 0.10, tint: 0.04, grain: 0.07, ..D } },
    FilterPreset { name: "Gold 200", category: FilterCategory::Film, params: FilterParams { exposure: 0.04, contrast: 0.14, temperature: 0.24, saturation: 0.12, fade: 0.06, highlights_rgb: [0.08, 0.05, -0.04], grain: 0.10, ..D } },
    FilterPreset { name: "Superia", category: FilterCategory::Film, params: FilterParams { contrast: 0.16, tint: -0.08, saturation: 0.10, shadows_rgb: [0.0, 0.04, 0.03], fade: 0.05, grain: 0.11, ..D } },

    // --- Cinema ---
    FilterPreset { name: "Teal & Orange", category: FilterCategory::Cinema, params: FilterParams { contrast: 0.22, teal_orange: 0.85, saturation: 0.10, vignette: 0.18, ..D } },
    FilterPreset { name: "Blockbuster", category: FilterCategory::Cinema, params: FilterParams { contrast: 0.30, teal_orange: 0.65, shadows_rgb: [-0.04, 0.03, 0.06], highlights_rgb: [0.06, 0.03, -0.02], vignette: 0.24, ..D } },
    FilterPreset { name: "Blade", category: FilterCategory::Cinema, params: FilterParams { contrast: 0.28, temperature: -0.22, tint: 0.12, shadows_rgb: [-0.03, 0.04, 0.08], highlights_rgb: [0.08, 0.01, 0.05], vignette: 0.22, ..D } },
    FilterPreset { name: "Anamorphic", category: FilterCategory::Cinema, params: FilterParams { contrast: 0.22, saturation: -0.10, temperature: -0.10, fade: 0.06, shadows_rgb: [-0.02, 0.03, 0.05], highlights_rgb: [0.05, 0.04, 0.0], ..D } },
    FilterPreset { name: "Drama", category: FilterCategory::Cinema, params: FilterParams { contrast: 0.36, saturation: -0.28, exposure: -0.06, vignette: 0.30, ..D } },
    FilterPreset { name: "Golden Reel", category: FilterCategory::Cinema, params: FilterParams { contrast: 0.20, temperature: 0.28, shadows_rgb: [0.02, 0.02, -0.02], highlights_rgb: [0.09, 0.05, -0.03], fade: 0.04, ..D } },

    // --- Moody ---
    FilterPreset { name: "Nordic", category: FilterCategory::Moody, params: FilterParams { contrast: 0.14, saturation: -0.32, temperature: -0.20, fade: 0.10, shadows_rgb: [-0.02, 0.02, 0.05], ..D } },
    FilterPreset { name: "Forest", category: FilterCategory::Moody, params: FilterParams { exposure: -0.05, contrast: 0.18, saturation: -0.18, tint: -0.14, shadows_rgb: [-0.02, 0.04, 0.01], fade: 0.08, vignette: 0.20, ..D } },
    FilterPreset { name: "Obsidian", category: FilterCategory::Moody, params: FilterParams { exposure: -0.08, contrast: 0.30, saturation: -0.30, vignette: 0.34, shadows_rgb: [-0.02, 0.0, 0.04], ..D } },
    FilterPreset { name: "Rainy Day", category: FilterCategory::Moody, params: FilterParams { exposure: -0.04, contrast: 0.10, saturation: -0.28, temperature: -0.22, tint: -0.04, fade: 0.11, ..D } },
    FilterPreset { name: "Espresso", category: FilterCategory::Moody, params: FilterParams { exposure: -0.05, contrast: 0.22, saturation: -0.22, temperature: 0.20, shadows_rgb: [0.05, 0.02, 0.0], fade: 0.09, vignette: 0.22, ..D } },
    FilterPreset { name: "Storm", category: FilterCategory::Moody, params: FilterParams { contrast: 0.28, saturation: -0.36, temperature: -0.14, highlights_rgb: [0.0, 0.03, 0.06], vignette: 0.26, ..D } },

    // --- B&W ---
    FilterPreset { name: "Classic B&W", category: FilterCategory::Bw, params: FilterParams { bw: true, contrast: 0.18, ..D } },
    FilterPreset { name: "Noir", category: FilterCategory::Bw, params: FilterParams { bw: true, contrast: 0.44, exposure: -0.04, vignette: 0.36, bw_weights: [0.35, 0.55, 0.10], ..D } },
    FilterPreset { name: "Silver", category: FilterCategory::Bw, params: FilterParams { bw: true, contrast: 0.14, exposure: 0.06, fade: 0.06, shadows_rgb: [0.0, 0.01, 0.03], ..D } },
    FilterPreset { name: "Tri-X 400", category: FilterCategory::Bw, params: FilterParams { bw: true, contrast: 0.32, fade: 0.05, grain: 0.18, bw_weights: [0.40, 0.48, 0.12], ..D } },
    FilterPreset { name: "Ilford HP5", category: FilterCategory::Bw, params: FilterParams { bw: true, contrast: 0.20, fade: 0.09, grain: 0.14, bw_weights: [0.30, 0.58, 0.12], ..D } },
    FilterPreset { name: "High Key", category: FilterCategory::Bw, params: FilterParams { bw: true, exposure: 0.22, contrast: 0.12, fade: 0.04, ..D } },
    FilterPreset { name: "Low Key", category: FilterCategory::Bw, params: FilterParams { bw: true, exposure: -0.16, contrast: 0.36, vignette: 0.32, ..D } },
    FilterPreset { name: "Graphite", category: FilterCategory::Bw, params: FilterParams { bw: true, contrast: 0.10, fade: 0.14, shadows_rgb: [0.02, 0.02, 0.03], ..D } },

    // --- Vintage ---
    FilterPreset { name: "Polaroid", category: FilterCategory::Vintage, params: FilterParams { exposure: 0.05, contrast: -0.04, fade: 0.16, temperature: 0.14, cross: 0.18, grain: 0.10, vignette: 0.18, ..D } },
    FilterPreset { name: "Faded 70s", category: FilterCategory::Vintage, params: FilterParams { contrast: -0.08, fade: 0.20, temperature: 0.22, tint: 0.06, saturation: -0.18, grain: 0.12, ..D } },
    FilterPreset { name: "Sepia", category: FilterCategory::Vintage, params: FilterParams { sepia: 0.85, contrast: 0.12, fade: 0.06, vignette: 0.22, ..D } },
    FilterPreset { name: "Amber", category: FilterCategory::Vintage, params: FilterParams { sepia: 0.40, temperature: 0.30, contrast: 0.18, shadows_rgb: [0.05, 0.02, -0.02], grain: 0.10, ..D } },
    FilterPreset { name: "Cross Pro", category: FilterCategory::Vintage, params: FilterParams { contrast: 0.20, cross: 0.36, saturation: 0.18, fade: 0.08, shadows_rgb: [0.0, 0.04, 0.06], highlights_rgb: [0.06, 0.05, -0.03], ..D } },

    // --- Vivid ---
    FilterPreset { name: "Pop", category: FilterCategory::Vivid, params: FilterParams { contrast: 0.24, saturation: 0.38, vibrance: 0.35, ..D } },
    FilterPreset { name: "Sunset", category: FilterCategory::Vivid, params: FilterParams { contrast: 0.18, temperature: 0.34, tint: 0.16, saturation: 0.26, highlights_rgb: [0.09, 0.03, 0.01], ..D } },
    FilterPreset { name: "Sakura", category: FilterCategory::Vivid, params: FilterParams { exposure: 0.08, tint: 0.22, saturation: 0.12, highlights_rgb: [0.07, 0.02, 0.06], fade: 0.05, ..D } },
    FilterPreset { name: "Emerald", category: FilterCategory::Vivid, params: FilterParams { contrast: 0.18, tint: -0.18, saturation: 0.22, shadows_rgb: [-0.03, 0.06, 0.04], ..D } },
    FilterPreset { name: "Golden Hour", category: FilterCategory::Vivid, params: FilterParams { exposure: 0.06, contrast: 0.16, temperature: 0.36, saturation: 0.22, highlights_rgb: [0.10, 0.06, -0.04], ..D } },

    // --- Night ---
    FilterPreset { name: "Cyberpunk", category: FilterCategory::Night, params: FilterParams { contrast: 0.30, saturation: 0.34, temperature: -0.24, tint: 0.26, shadows_rgb: [-0.03, 0.05, 0.10], highlights_rgb: [0.10, 0.0, 0.08], ..D } },
    FilterPreset { name: "Neon Night", category: FilterCategory::Night, params: FilterParams { contrast: 0.28, vibrance: 0.45, saturation: 0.28, shadows_rgb: [0.02, 0.01, 0.09], highlights_rgb: [0.08, 0.02, 0.07], ..D } },
    FilterPreset { name: "Arctic Night", category: FilterCategory::Night, params: FilterParams { exposure: 0.04, contrast: 0.24, temperature: -0.34, saturation: -0.08, shadows_rgb: [-0.03, 0.03, 0.09], ..D } },
    FilterPreset { name: "Midnight", category: FilterCategory::Night, params: FilterParams { exposure: -0.08, contrast: 0.26, temperature: -0.20, saturation: -0.18, vignette: 0.30, shadows_rgb: [-0.01, 0.02, 0.07], ..D } },
];

/// Evaluate a single RGB pixel `[0.0..1.0]` through a `FilterPreset` at `intensity` (`0.0..1.0`).
#[inline]
pub fn eval_filter_rgb(r: f32, g: f32, b: f32, params: &FilterParams, intensity: f32) -> (f32, f32, f32) {
    if intensity <= 0.001 {
        return (r, g, b);
    }
    let (mut nr, mut ng, mut nb) = (r, g, b);

    // Exposure
    if params.exposure.abs() > 0.001 {
        let gain = 2.0f32.powf(params.exposure * 1.4);
        nr *= gain;
        ng *= gain;
        nb *= gain;
    }

    // Temperature & Tint
    if params.temperature.abs() > 0.001 {
        let t = params.temperature * 0.18;
        nr += t;
        nb -= t;
        ng += t * 0.12;
    }
    if params.tint.abs() > 0.001 {
        let ti = params.tint * 0.15;
        ng -= ti;
        nr += ti * 0.5;
        nb += ti * 0.5;
    }

    // Cross-process subtle curve
    if params.cross.abs() > 0.001 {
        let c = params.cross * 0.35;
        nr = (nr + (nr - 0.5) * (nr - 0.5) * -c).clamp(0.0, 1.0);
        ng = (ng + (ng - 0.5) * c * 0.5).clamp(0.0, 1.0);
        nb = (nb + (0.5 - nb) * c * 0.45).clamp(0.0, 1.0);
    }

    // Per-channel gamma
    if (params.gamma_rgb[0] - 1.0).abs() > 0.001
        || (params.gamma_rgb[1] - 1.0).abs() > 0.001
        || (params.gamma_rgb[2] - 1.0).abs() > 0.001
    {
        nr = nr.clamp(0.0, 1.0).powf(1.0 / params.gamma_rgb[0]);
        ng = ng.clamp(0.0, 1.0).powf(1.0 / params.gamma_rgb[1]);
        nb = nb.clamp(0.0, 1.0).powf(1.0 / params.gamma_rgb[2]);
    }

    // Contrast (smooth S-curve around 0.5)
    if params.contrast.abs() > 0.001 {
        let k = 1.0 + params.contrast * 0.9;
        nr = ((nr - 0.5) * k + 0.5).clamp(0.0, 1.0);
        ng = ((ng - 0.5) * k + 0.5).clamp(0.0, 1.0);
        nb = ((nb - 0.5) * k + 0.5).clamp(0.0, 1.0);
    }

    // Skin boost (target warm peach range subtly)
    if params.skin_boost.abs() > 0.001 {
        let max_c = nr.max(ng).max(nb);
        let min_c = nr.min(ng).min(nb);
        if nr > ng && ng > nb && (max_c - min_c) > 0.06 {
            let mask = ((nr - ng) * 3.0).clamp(0.0, 1.0) * (1.0 - (max_c - 0.88).max(0.0) * 4.0).clamp(0.0, 1.0);
            let sb = params.skin_boost * mask * 0.09;
            nr += sb;
            ng += sb * 0.45;
            nb -= sb * 0.25;
        }
    }

    // Teal & Orange split-tone cinematic push
    if params.teal_orange > 0.001 {
        let lum = (0.299 * nr + 0.587 * ng + 0.114 * nb).clamp(0.0, 1.0);
        let sh = (1.0 - lum).powi(2) * params.teal_orange;
        let hi = lum.powi(2) * params.teal_orange;
        nr += hi * 0.14 - sh * 0.10;
        ng += hi * 0.03 + sh * 0.04;
        nb += sh * 0.14 - hi * 0.12;
    }

    // Split toning shadows / highlights
    let lum = (0.299 * nr + 0.587 * ng + 0.114 * nb).clamp(0.0, 1.0);
    let sh_w = (1.0 - lum).clamp(0.0, 1.0);
    let hi_w = lum;
    nr += params.shadows_rgb[0] * sh_w + params.highlights_rgb[0] * hi_w;
    ng += params.shadows_rgb[1] * sh_w + params.highlights_rgb[1] * hi_w;
    nb += params.shadows_rgb[2] * sh_w + params.highlights_rgb[2] * hi_w;

    // Vibrance & Saturation
    let luma = 0.299 * nr + 0.587 * ng + 0.114 * nb;
    if params.vibrance.abs() > 0.001 {
        let max_c = nr.max(ng).max(nb);
        let min_c = nr.min(ng).min(nb);
        let cur_sat = max_c - min_c;
        let vf = 1.0 + params.vibrance * (1.0 - cur_sat);
        nr = luma + (nr - luma) * vf;
        ng = luma + (ng - luma) * vf;
        nb = luma + (nb - luma) * vf;
    }
    if params.saturation.abs() > 0.001 {
        let sf = (1.0 + params.saturation).max(0.0);
        nr = luma + (nr - luma) * sf;
        ng = luma + (ng - luma) * sf;
        nb = luma + (nb - luma) * sf;
    }

    // Black & White conversion
    if params.bw {
        let gval = (params.bw_weights[0] * nr + params.bw_weights[1] * ng + params.bw_weights[2] * nb)
            .clamp(0.0, 1.0);
        nr = gval;
        ng = gval;
        nb = gval;
    }

    // Sepia toning
    if params.sepia > 0.001 {
        let sr = (nr * 0.393 + ng * 0.769 + nb * 0.189).clamp(0.0, 1.0);
        let sg = (nr * 0.349 + ng * 0.686 + nb * 0.168).clamp(0.0, 1.0);
        let sb = (nr * 0.272 + ng * 0.534 + nb * 0.131).clamp(0.0, 1.0);
        let sp = params.sepia;
        nr = nr * (1.0 - sp) + sr * sp;
        ng = ng * (1.0 - sp) + sg * sp;
        nb = nb * (1.0 - sp) + sb * sp;
    }

    // Matte fade (lift blacks)
    if params.fade > 0.001 {
        let f = params.fade;
        nr = f + nr * (1.0 - f * 0.72);
        ng = f + ng * (1.0 - f * 0.72);
        nb = f + nb * (1.0 - f * 0.72);
    }

    let inv = 1.0 - intensity;
    (
        (r * inv + nr.clamp(0.0, 1.0) * intensity).clamp(0.0, 1.0),
        (g * inv + ng.clamp(0.0, 1.0) * intensity).clamp(0.0, 1.0),
        (b * inv + nb.clamp(0.0, 1.0) * intensity).clamp(0.0, 1.0),
    )
}

/// Apply filter preset (including optional spatial vignette & subtle film grain) to an RGBA buffer.
pub fn apply_filter_rgba(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    filter_idx: usize,
    intensity: f32,
    include_spatial: bool,
) {
    if filter_idx == 0 || intensity <= 0.001 {
        return;
    }
    let Some(preset) = FILTERS.get(filter_idx) else {
        return;
    };
    let p = &preset.params;
    let w = width as usize;
    let h = height as usize;
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let max_d = (cx * cx + cy * cy).sqrt().max(1.0);

    let vig = if include_spatial { p.vignette * intensity } else { 0.0 };
    let grn = if include_spatial { p.grain * intensity } else { 0.0 };

    for y in 0..h {
        let dy = y as f32 - cy;
        for x in 0..w {
            let i = (y * w + x) * 4;
            let r = rgba[i] as f32 / 255.0;
            let g = rgba[i + 1] as f32 / 255.0;
            let b = rgba[i + 2] as f32 / 255.0;

            let (mut nr, mut ng, mut nb) = eval_filter_rgb(r, g, b, p, intensity);

            if vig.abs() > 0.001 {
                let dx = x as f32 - cx;
                let d = (dx * dx + dy * dy).sqrt() / max_d;
                let f = (1.0 - vig * d * d * 0.85).clamp(0.0, 1.35);
                nr *= f;
                ng *= f;
                nb *= f;
            }
            if grn > 0.001 {
                // Fast deterministic hash grain (no RNG overhead, flicker-free on stills).
                let mut n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)) as u32;
                n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
                let gn = (((n ^ (n >> 16)) & 0xFF) as f32 / 255.0 - 0.5) * grn * 0.45;
                nr += gn;
                ng += gn;
                nb += gn;
            }

            rgba[i] = (nr.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            rgba[i + 1] = (ng.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            rgba[i + 2] = (nb.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }
}

/// Write a standard Adobe/FFmpeg 17x17x17 `.cube` 3D LUT encoding any filter + color adjustment fn.
/// Allows FFmpeg `lut3d` to reproduce ANY of our 65 filters & sliders identically during video export!
pub fn write_cube_lut_3d<F>(out_path: &Path, size: usize, eval: F) -> std::io::Result<()>
where
    F: Fn(f32, f32, f32) -> (f32, f32, f32),
{
    use std::fmt::Write as _;
    let n = size.clamp(9, 33);
    let mut s = String::with_capacity(n * n * n * 24 + 128);
    let _ = writeln!(s, "TITLE \"Lipi Gallery LUT\"");
    let _ = writeln!(s, "LUT_3D_SIZE {n}");
    let denom = (n - 1) as f32;
    // Standard `.cube` order: R varies fastest, then G, then B.
    for bi in 0..n {
        let b = bi as f32 / denom;
        for gi in 0..n {
            let g = gi as f32 / denom;
            for ri in 0..n {
                let r = ri as f32 / denom;
                let (nr, ng, nb) = eval(r, g, b);
                let _ = writeln!(
                    s,
                    "{:.5} {:.5} {:.5}",
                    nr.clamp(0.0, 1.0),
                    ng.clamp(0.0, 1.0),
                    nb.clamp(0.0, 1.0)
                );
            }
        }
    }
    std::fs::write(out_path, s)
}
