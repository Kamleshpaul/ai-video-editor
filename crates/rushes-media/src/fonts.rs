//! Installed and user-supplied fonts.
use crate::{MediaError, Result};
use objc2_core_foundation::{
    CFArray, CFDictionary, CFError, CFNumber, CFRetained, CFString, CFType, CFURL,
};
use objc2_core_text::{
    CTFontCollection, CTFontDescriptor, CTFontManagerCreateFontDescriptorsFromURL,
    CTFontManagerError, CTFontManagerRegisterFontsForURL, CTFontManagerScope,
    kCTFontFamilyNameAttribute, kCTFontTraitsAttribute, kCTFontWeightTrait,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq)]
pub struct FontInfo {
    pub family: String,
    /// Available weights, 100..=900, sorted.
    pub weights: Vec<u16>,
}

/// Every usable family (no dot-prefixed system ones), sorted by name. Cached after the first call.
pub fn families() -> Vec<FontInfo> {
    static CACHE: OnceLock<Vec<FontInfo>> = OnceLock::new();
    CACHE.get_or_init(load_families).clone()
}

fn load_families() -> Vec<FontInfo> {
    let mut map: BTreeMap<String, BTreeSet<u16>> = BTreeMap::new();

    // SAFETY: `options` is None, which Core Text documents as all available fonts with defaults.
    let collection = unsafe { CTFontCollection::from_available_fonts(None) };
    // SAFETY: `collection` is a valid CTFontCollection created above.
    let Some(descriptors) = (unsafe { collection.matching_font_descriptors() }) else {
        return Vec::new();
    };

    let opaque: &CFArray = &descriptors;
    // SAFETY: The descriptors returned by `CTFontCollection::matching_font_descriptors` are
    // `CTFontDescriptor` instances.
    let typed: &CFArray<CTFontDescriptor> = unsafe { opaque.cast_unchecked() };
    for i in 0..typed.len() {
        let Some(desc) = typed.get(i) else {
            continue;
        };
        let Some(family) = descriptor_family(&desc) else {
            continue;
        };
        if family.is_empty() || family.starts_with('.') {
            continue;
        }
        let weight = descriptor_weight(&desc).unwrap_or(400);
        map.entry(family).or_default().insert(weight);
    }

    map.into_iter()
        .map(|(family, weights)| FontInfo {
            family,
            weights: weights.into_iter().collect(),
        })
        .collect()
}

fn descriptor_family(desc: &CTFontDescriptor) -> Option<String> {
    // SAFETY: `kCTFontFamilyNameAttribute` is a valid Core Text attribute key.
    let attr: CFRetained<CFType> = unsafe { desc.attribute(kCTFontFamilyNameAttribute) }?;
    let name: &CFString = attr.downcast_ref()?;
    Some(name.to_string())
}

fn descriptor_weight(desc: &CTFontDescriptor) -> Option<u16> {
    // SAFETY: `kCTFontTraitsAttribute` is a valid Core Text attribute key.
    let attr: CFRetained<CFType> = unsafe { desc.attribute(kCTFontTraitsAttribute) }?;
    let dict: &CFDictionary = attr.downcast_ref()?;
    // SAFETY: `kCTFontTraitsAttribute` maps `CFString` keys to `CFType` values.
    let typed: &CFDictionary<CFString, CFType> = unsafe { dict.cast_unchecked() };
    // SAFETY: `kCTFontWeightTrait` is a valid Core Text trait key.
    let weight_val = typed.get(unsafe { kCTFontWeightTrait })?;
    let num: &CFNumber = weight_val.downcast_ref()?;
    let trait_val = num.as_f64()?;
    Some(weight_trait_to_css(trait_val))
}

/// Maps Core Text's `kCTFontWeightTrait` (-1.0..=1.0) to a CSS weight in 100..=900.
pub(crate) fn weight_trait_to_css(w: f64) -> u16 {
    if !w.is_finite() {
        return 400;
    }
    if w < -0.7 {
        100
    } else if w < -0.5 {
        200
    } else if w < -0.2 {
        300
    } else if w < 0.1 {
        400
    } else if w < 0.26 {
        500
    } else if w < 0.35 {
        600
    } else if w < 0.48 {
        700
    } else if w < 0.59 {
        800
    } else {
        900
    }
}

/// Registers a .ttf/.otf/.ttc for this process and returns its family name. Registering the same
/// file again is fine.
pub fn register_font(path: &Path) -> Result<String> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| MediaError::Message(format!("Failed to resolve font path {}: {e}", path.display())))?
            .join(path)
    };
    if !abs.is_file() {
        return Err(MediaError::Message(format!("Font file not found: {}", abs.display())));
    }
    let url = CFURL::from_file_path(&abs)
        .ok_or_else(|| MediaError::Message(format!("Invalid font path: {}", abs.display())))?;

    // Inspect descriptors first so we can report the family name and verify the file contains a font.
    // SAFETY: `url` is a valid file CFURL.
    let descriptors = unsafe { CTFontManagerCreateFontDescriptorsFromURL(&url) }
        .ok_or_else(|| MediaError::Message(format!("Not a valid font file: {}", abs.display())))?;
    let opaque: &CFArray = &descriptors;
    // SAFETY: `CTFontManagerCreateFontDescriptorsFromURL` returns an array of `CTFontDescriptor`.
    let typed: &CFArray<CTFontDescriptor> = unsafe { opaque.cast_unchecked() };
    let first = typed
        .get(0)
        .ok_or_else(|| MediaError::Message(format!("No font descriptors found in {}", abs.display())))?;
    let family = descriptor_family(&first)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| MediaError::Message(format!("Font has no family name: {}", abs.display())))?;

    let mut error: *mut CFError = ptr::null_mut();
    // SAFETY: `url` is a valid file CFURL, and `&mut error` is a valid out-pointer initialized to null.
    let ok = unsafe { CTFontManagerRegisterFontsForURL(&url, CTFontManagerScope::Process, &mut error) };
    if !ok {
        if let Some(err_ptr) = ptr::NonNull::new(error) {
            // SAFETY: Core Text follows the Create/Copy rule for the out-error when returning false;
            // we take ownership of the retained `CFError` so it is released on drop.
            let cf_err = unsafe { CFRetained::from_raw(err_ptr) };
            let code = cf_err.code();
            if code != CTFontManagerError::AlreadyRegistered.0
                && code != CTFontManagerError::DuplicatedName.0
            {
                let msg = cf_err
                    .description()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("Core Text error {code}"));
                return Err(MediaError::Message(format!(
                    "Failed to register font {}: {msg}",
                    abs.display()
                )));
            }
        } else {
            return Err(MediaError::Message(format!(
                "Failed to register font {}: unknown Core Text error",
                abs.display()
            )));
        }
    }

    Ok(family)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_mapping_is_monotonic_and_bounded() {
        let samples = [-1.0, -0.8, -0.6, -0.4, 0.0, 0.23, 0.3, 0.4, 0.56, 0.62, 1.0];
        let mapped: Vec<u16> = samples.iter().map(|&w| weight_trait_to_css(w)).collect();
        assert_eq!(mapped[0], 100);
        assert_eq!(mapped[4], 400);
        assert_eq!(mapped[7], 700);
        assert_eq!(*mapped.last().unwrap(), 900);
        for w in mapped.windows(2) {
            assert!(w[0] <= w[1]);
        }
        assert_eq!(weight_trait_to_css(f64::NAN), 400);
    }

    #[test]
    fn families_sorted_and_skip_dot_prefixed() {
        let fams = families();
        assert!(!fams.is_empty(), "expected macOS to have installed fonts");
        for f in &fams {
            assert!(!f.family.starts_with('.'), "dot-prefixed family leaked: {}", f.family);
            assert!(!f.weights.is_empty());
            assert!(f.weights.windows(2).all(|w| w[0] < w[1]));
            assert!(f.weights.iter().all(|&w| (100..=900).contains(&w)));
        }
        assert!(fams.windows(2).all(|w| w[0].family <= w[1].family));
    }

    #[test]
    fn register_font_rejects_missing_and_invalid_files() {
        assert!(register_font(Path::new("/nonexistent/font.ttf")).is_err());
        let not_a_font = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/still.png");
        if not_a_font.exists() {
            assert!(register_font(&not_a_font).is_err());
        }
    }

    #[test]
    fn register_font_succeeds_and_is_idempotent() {
        let candidate = Path::new("/System/Library/Fonts/Supplemental/Andale Mono.ttf");
        if !candidate.is_file() {
            return;
        }
        let fam1 = register_font(candidate).expect("first register_font");
        assert!(!fam1.is_empty());
        let fam2 = register_font(candidate).expect("second register_font");
        assert_eq!(fam1, fam2);
    }
}
