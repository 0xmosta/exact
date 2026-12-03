//! Material 3's switch under the Material look (`Switch.kt` at the pinned
//! Compose Material 3 version): 52 × 32 dp pill track, outlined with a 16 dp
//! thumb when off, filled with a 24 dp thumb when on, honoring `accent-color`,
//! disabled states, RTL, and custom sizes.
use super::material_tests::{id, material_process};
use super::*;

const SWITCHES: &str = r##"component App
  view
    column padding=16 gap=16 align-items="flex-start" background-color="#ffffff"
      input type="checkbox" role="switch" testId="off"
      input type="checkbox" role="switch" checked=true testId="on"
      input type="checkbox" role="switch" checked=true accent-color="#0b66d6" testId="accent"
      input type="checkbox" role="switch" checked=true accent-color="#ffeeaa" testId="pale-accent"
      input type="checkbox" role="switch" disabled=true testId="disabled-off"
      input type="checkbox" role="switch" checked=true disabled=true testId="disabled-on"
      input type="checkbox" role="switch" direction="rtl" testId="rtl-off"
      input type="checkbox" role="switch" checked=true direction="rtl" testId="rtl-on"
      input type="checkbox" role="switch" checked=true width=40 height=24 testId="sized"
"##;

fn baseline_palette() -> Palette {
    let mut palette = Palette {
        light: [0; MATERIAL_ROLES],
        dark: [0; MATERIAL_ROLES],
    };
    for (role, light, dark) in [
        (Material::Primary, 0xff67_50a4, 0xffd0_bcffu32),
        (Material::OnPrimary, 0xffff_ffff, 0xff38_1e72),
        (Material::SecondaryContainer, 0xffe8_def8, 0xff4a_4458),
        (Material::Surface, 0xfffe_f7ff, 0xff14_1218),
        (Material::OnSurface, 0xff1d_1b20, 0xffe6_e0e9),
        (Material::OnSurfaceVariant, 0xff49_454f, 0xffca_c4d0),
        (Material::SurfaceContainerLow, 0xfff7_f2fa, 0xff1d_1b20),
        (Material::SurfaceContainer, 0xfff3_edf7, 0xff21_1f26),
        (Material::SurfaceContainerHigh, 0xffec_e6f0, 0xff2b_2930),
        (Material::SurfaceContainerHighest, 0xffe6_e0e9, 0xff36_343b),
        (Material::OutlineVariant, 0xffca_c4d0, 0xff49_454f),
        (Material::Outline, 0xff79_747e, 0xff93_8f99),
        (Material::Error, 0xffb3_261e, 0xfff2_b8b5),
    ] {
        palette.light[role as usize] = light;
        palette.dark[role as usize] = dark;
    }
    palette
}

fn pixel(p: &mut Presenter<()>, x: f32, y: f32) -> [u8; 4] {
    let frame = p.frame();
    let at = |v: f32| (v * 2.0) as u32;
    let c = frame.pixel(at(x), at(y)).unwrap().demultiply();
    [c.red(), c.green(), c.blue(), c.alpha()]
}

#[test]
fn material_translucent_accent_takes_the_ink_that_reads_over_its_ground() {
    if material_process() {
        super::accent_tests::assert_accent_ink(true);
        super::accent_tests::assert_designed_accent_ink(Some(&baseline_palette()));
    }
}

#[test]
fn materials_switch_draws_outlined_off_track_and_m3_geometry() {
    if !material_process() {
        return;
    }
    let palette = baseline_palette();
    let (mut p, error) = Presenter::boot_with_fixture_fonts(
        &crate::test_plan(SWITCHES),
        (),
        (400., 700.),
        2.0,
        PathBuf::new(),
        PainterChoice::Cpu,
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    p.set_palette(&palette);
    p.frame();

    let surface_highest = [0xe6, 0xe0, 0xe9, 0xff];
    let outline = [0x79, 0x74, 0x7e, 0xff];
    let primary = [0x67, 0x50, 0xa4, 0xff];
    let on_primary = [0xff, 0xff, 0xff, 0xff];
    let surface = [0xfe, 0xf7, 0xff, 0xff];

    // Off switch: 52 x 32 dp, surfaceContainerHighest track, 2 dp outline border,
    // 16 dp outline thumb centred at (16, 16) — opaque and clearly visible on white.
    let off = p.rect_of(id(&p, "off")).unwrap();
    assert_eq!((off.2, off.3), (52.0, 32.0));
    assert_eq!(
        pixel(&mut p, off.0 + 1.0, off.1 + 16.0),
        outline,
        "left border"
    );
    assert_eq!(
        pixel(&mut p, off.0 + 51.0, off.1 + 16.0),
        outline,
        "right border"
    );
    assert_eq!(
        pixel(&mut p, off.0 + 26.0, off.1 + 1.0),
        outline,
        "top border"
    );
    assert_eq!(
        pixel(&mut p, off.0 + 36.0, off.1 + 16.0),
        surface_highest,
        "off track fill"
    );
    assert_eq!(
        pixel(&mut p, off.0 + 16.0, off.1 + 16.0),
        outline,
        "off 16 dp thumb centre"
    );
    assert_eq!(
        pixel(&mut p, off.0 + 6.0, off.1 + 16.0),
        surface_highest,
        "gap between border (0..2) and 16 dp thumb (8..24)"
    );

    // On switch: 52 x 32 dp, primary track with no outline, 24 dp onPrimary thumb at (36, 16).
    let on = p.rect_of(id(&p, "on")).unwrap();
    assert_eq!((on.2, on.3), (52.0, 32.0));
    assert_eq!(
        pixel(&mut p, on.0 + 1.0, on.1 + 16.0),
        primary,
        "no outline when on"
    );
    assert_eq!(
        pixel(&mut p, on.0 + 14.0, on.1 + 16.0),
        primary,
        "on track fill"
    );
    assert_eq!(
        pixel(&mut p, on.0 + 36.0, on.1 + 16.0),
        on_primary,
        "on 24 dp thumb centre"
    );
    assert_eq!(
        pixel(&mut p, on.0 + 26.0, on.1 + 16.0),
        on_primary,
        "24 dp thumb spans x + 24..48"
    );

    // Authored accent-color overrides primary on the checked track and picks contrasting thumb ink.
    let accent = p.rect_of(id(&p, "accent")).unwrap();
    assert_eq!(
        pixel(&mut p, accent.0 + 14.0, accent.1 + 16.0),
        [0x0b, 0x66, 0xd6, 0xff]
    );
    assert_eq!(
        pixel(&mut p, accent.0 + 36.0, accent.1 + 16.0),
        [0xff, 0xff, 0xff, 0xff]
    );
    let pale = p.rect_of(id(&p, "pale-accent")).unwrap();
    assert_eq!(
        pixel(&mut p, pale.0 + 14.0, pale.1 + 16.0),
        [0xff, 0xee, 0xaa, 0xff]
    );
    assert_eq!(pixel(&mut p, pale.0 + 36.0, pale.1 + 16.0), [0, 0, 0, 255]);

    // Disabled off & on: distinct from white and from enabled states, composited over surface.
    let dis_off = p.rect_of(id(&p, "disabled-off")).unwrap();
    assert_ne!(pixel(&mut p, dis_off.0 + 1.0, dis_off.1 + 16.0), [0xff; 4]);
    assert_ne!(pixel(&mut p, dis_off.0 + 16.0, dis_off.1 + 16.0), outline);
    let dis_on = p.rect_of(id(&p, "disabled-on")).unwrap();
    assert_ne!(pixel(&mut p, dis_on.0 + 14.0, dis_on.1 + 16.0), primary);
    assert_eq!(pixel(&mut p, dis_on.0 + 36.0, dis_on.1 + 16.0), surface);

    // RTL mirrors the thumb end.
    let rtl_off = p.rect_of(id(&p, "rtl-off")).unwrap();
    assert_eq!(
        pixel(&mut p, rtl_off.0 + 36.0, rtl_off.1 + 16.0),
        outline,
        "rtl off thumb on right"
    );
    assert_eq!(
        pixel(&mut p, rtl_off.0 + 16.0, rtl_off.1 + 16.0),
        surface_highest
    );
    let rtl_on = p.rect_of(id(&p, "rtl-on")).unwrap();
    assert_eq!(
        pixel(&mut p, rtl_on.0 + 16.0, rtl_on.1 + 16.0),
        on_primary,
        "rtl on thumb on left"
    );
    assert_eq!(pixel(&mut p, rtl_on.0 + 36.0, rtl_on.1 + 16.0), primary);

    // Authored width/height keeps the authored box and scales the thumb.
    let sized = p.rect_of(id(&p, "sized")).unwrap();
    assert_eq!((sized.2, sized.3), (40.0, 24.0));
    assert_eq!(pixel(&mut p, sized.0 + 10.0, sized.1 + 12.0), primary);
    assert_eq!(pixel(&mut p, sized.0 + 28.0, sized.1 + 12.0), on_primary);

    // Dark scheme uses dark palette roles.
    p.set_system_scheme(true);
    p.frame();
    assert_eq!(
        pixel(&mut p, off.0 + 1.0, off.1 + 16.0),
        [0x93, 0x8f, 0x99, 0xff]
    );
    assert_eq!(
        pixel(&mut p, off.0 + 36.0, off.1 + 16.0),
        [0x36, 0x34, 0x3b, 0xff]
    );
    assert_eq!(
        pixel(&mut p, on.0 + 14.0, on.1 + 16.0),
        [0xd0, 0xbc, 0xff, 0xff]
    );
    assert_eq!(
        pixel(&mut p, on.0 + 36.0, on.1 + 16.0),
        [0x38, 0x1e, 0x72, 0xff]
    );
}

#[test]
fn rtl_switch_thumb_follows_checked_state_and_direction() {
    if !material_process() {
        return;
    }
    for on in [false, true] {
        let source = format!(
            r#"component App
  view
    column direction="rtl" align-items="flex-start"
      input type="checkbox" switch checked={on} testId="switch"
"#
        );
        let (mut p, error) = Presenter::boot_with_fixture_fonts(
            &crate::test_plan(&source),
            (),
            (200., 100.),
            1.,
            PathBuf::new(),
            PainterChoice::Cpu,
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
        p.frame();
        let (x, y, w, h) = p.rect_of(id(&p, "switch")).unwrap();
        let frame = p.frame();
        let at = |right: bool| {
            frame
                .pixel(
                    (x + if right { w - h / 2. } else { h / 2. }) as u32,
                    (y + h / 2.) as u32,
                )
                .unwrap()
                .demultiply()
        };
        let thumb = at(!on);
        let track = at(on);
        assert!(
            if on {
                thumb.red() > track.red()
            } else {
                thumb.red() < track.red()
            },
            "on={on}: thumb {thumb:?}, track {track:?}"
        );
    }
}
