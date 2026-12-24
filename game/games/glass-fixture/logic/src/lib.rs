use exact_game::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Args)]
pub struct Effects {
    #[live]
    pub glass: bool,
    #[live]
    pub grade: bool,
    #[live]
    pub depth: bool,
    #[live]
    pub single: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Presentation)]
pub struct Layer(pub Effects);

pub struct GlassFixture;
impl Game for GlassFixture {
    const ID: &'static str = "glass-fixture";
    type Args = Effects;

    fn samples(args: &Effects) -> SceneSamples {
        if args.single {
            SceneSamples::One
        } else {
            SceneSamples::Four
        }
    }

    fn setup(world: &mut World, _: &Effects) {
        world.insert_resource(Environment {
            background: Some([0.; 3].into()),
            bloom: Some(Bloom::default()),
            fog: None,
            tone_mapping: ToneMapping::None,
            ..Default::default()
        });
        world.spawn_named("camera", (Transform::at(0., 0., 5.), Camera::default()));
        world.spawn((
            Transform::default(),
            Mesh::cube(2.),
            Material::glow([3., 0., 0.]),
        ));
    }

    fn tick(_: &mut World, _: &Input, _: &Effects) {}

    fn present(world: &mut Present<'_>, args: &Effects) {
        world.insert(world.named("camera").unwrap(), Layer(*args));
    }
}
