//! A long same-map teleport freezes the frame until the destination is drawn, and the count of
//! frames the window presents, which the instruments read.
//!
//! The reference's near-teleport snap (`0x617e90`, from the drain arm `0x6164db`) calls
//! `0x630bd0` when it moved the mover more than 30 yards (`d² > 900`), and when the mover is the
//! unit the world view follows, that reloads the destination in place: `0x66fc80` recentres the
//! streaming windows and `0x694920` runs one full map update (`0x698390`: tiles, doodads, map
//! objects) with reads made synchronous (`0x86a2d0`) and waits for every one (`0x443d30`). The
//! ack's apply runs in the frame-time step (category 5), an apply-now `MSG_MOVE_TELEPORT` in the
//! packet step (category 6), both ahead of the frame pass that presents (0x11), so no frame is
//! presented until the destination is in, the next one shows it whole, and no loading
//! screen is raised. Window messages arriving meanwhile wait in the queue and are delivered, in
//! order, by the next tick's input step (`0x42c9f0`).
//!
//! Here the destination streams in over frames under the settle hold, so the frame is frozen
//! instead: while [`PresentHold`] is up the render world draws no camera and withholds the
//! present, so the window keeps the last frame it presented, and the input in the window's stream
//! is kept back and handed in, in order, on the first frame after. bevy makes its typed input
//! messages and the window's cursor from that stream (`send_typed_window_events`), so the pointer
//! the pick and hover read holds where it was on the last frame shown, and no `OnEnter`,
//! `OnLeave` or tooltip fires under the frozen frame. The hold ends with the settle hold, on the destination's residency
//! (`WorldLoadProgress::presentable`) or its stall budget.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use bevy::ecs::message::MessageCursor;
use bevy::prelude::*;
use bevy::render::camera::SortedCameras;
use bevy::render::extract_resource::{extract_resource, ExtractResource};
use bevy::render::render_resource::SurfaceTexture;
use bevy::render::renderer::render_system;
use bevy::render::view::ExtractedWindow;
use bevy::render::{ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::window::{PrimaryWindow, RawCursorMoved, WindowEvent, WindowEventSystems};

/// Whether this frame is withheld from the window: decided in `PostUpdate` from the settle hold of
/// a snap that reloads the world ([`crate::player::Player::holds_the_frame`]), and extracted with
/// the frame it decides.
#[derive(Resource, Clone, Copy, Default, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub(crate) struct PresentHold {
    held: bool,
}

impl PresentHold {
    /// This frame renders but does not present.
    pub(crate) fn held(&self) -> bool {
        self.held
    }

    /// A held frame, for tests.
    #[cfg(test)]
    pub(crate) fn holding() -> Self {
        Self { held: true }
    }
}

/// `PostUpdate`: hold the frame while a reloading snap's settle hold is up.
pub(crate) fn decide_present_hold(
    player: Option<Res<crate::player::Player>>,
    mut hold: ResMut<PresentHold>,
    mut frames: Local<u32>,
) {
    let held = player.is_some_and(|p| p.holds_the_frame());
    if held {
        *frames += 1;
    }
    if hold.held != held {
        hold.held = held;
        if held {
            info!("frame: held — a same-map teleport reloads the destination");
        } else {
            info!("frame: resumed after {} held frames", *frames);
            *frames = 0;
        }
    }
}

/// Frames presented so far: one per render that presented at least one window.
#[derive(Resource, Clone, Default)]
pub(crate) struct Presents(Arc<AtomicU64>);

impl Presents {
    /// The count so far. Under pipelined rendering a frame's present lands while the main world
    /// runs the next frame, so a reader in the main world sees it a frame or two late.
    pub(crate) fn count(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// Render world: the windows holding a swap-chain texture going into this frame's render.
#[derive(Resource, Default)]
struct Acquired(Vec<Entity>);

/// Render world: the swap-chain textures a held frame keeps from `render_system`'s present.
#[derive(Resource, Default)]
struct Withheld(Vec<(Entity, SurfaceTexture)>);

/// Render world, before `render_system`: note which windows hold a texture to present.
fn note_acquired(windows: Query<(Entity, &ExtractedWindow)>, mut acquired: ResMut<Acquired>) {
    acquired.0.clear();
    acquired.0.extend(
        windows
            .iter()
            .filter(|(_, w)| w.swap_chain_texture.is_some())
            .map(|(e, _)| e),
    );
}

/// Render world, before `render_system`: a held frame runs no camera's graph, as the reference's
/// blocked tick runs no frame pass, and presents nothing: each window's texture is taken so the
/// present finds none, and the window keeps the last frame it presented.
fn withhold_present(
    hold: Option<Res<PresentHold>>,
    mut sorted: ResMut<SortedCameras>,
    mut windows: Query<(Entity, &mut ExtractedWindow)>,
    mut withheld: ResMut<Withheld>,
) {
    if !hold.is_some_and(|h| h.held) {
        return;
    }
    sorted.0.clear();
    for (entity, mut window) in &mut windows {
        if let Some(texture) = window.swap_chain_texture.take() {
            withheld.0.push((entity, texture));
        }
    }
}

/// Render world, after `render_system`: a window that held a texture and holds none presented it;
/// one withheld did not.
fn count_presents(
    windows: Query<&ExtractedWindow>,
    acquired: Res<Acquired>,
    withheld: Res<Withheld>,
    presents: Res<Presents>,
) {
    let presented = acquired
        .0
        .iter()
        .filter(|&&e| !withheld.0.iter().any(|&(w, _)| w == e))
        .any(|e| {
            windows
                .get(*e)
                .is_ok_and(|w| w.swap_chain_texture.is_none())
        });
    if presented {
        presents.0.fetch_add(1, Ordering::Relaxed);
    }
}

/// Render world, after `render_system`: hand the textures back, so each window keeps its texture
/// into the next frame (`prepare_windows` acquires none), which draws over it. Never dropped
/// unpresented: Vulkan's discard is a no-op that leaves the image acquired.
fn restore_withheld(mut windows: Query<&mut ExtractedWindow>, mut withheld: ResMut<Withheld>) {
    for (entity, texture) in withheld.0.drain(..) {
        if let Ok(mut window) = windows.get_mut(entity) {
            window.swap_chain_texture = Some(texture);
        }
    }
}

/// The input the window queued on held frames, taken off its stream ahead of every reader.
#[derive(Resource, Default)]
struct HeldInput {
    cursor: MessageCursor<WindowEvent>,
    held: Vec<WindowEvent>,
    /// [`Self::held`] is what came after a focus loss handed in last frame, so its moves have
    /// given way already ([`one_move_to_the_live_cursor`]).
    behind_a_loss: bool,
}

/// Input, which the reference's input step would pump, and not the window's own state (its size,
/// focus, scale and close request), which passes a held frame as it comes.
fn is_input(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::KeyboardInput(_)
            | WindowEvent::KeyboardFocusLost(_)
            | WindowEvent::MouseButtonInput(_)
            | WindowEvent::MouseMotion(_)
            | WindowEvent::MouseWheel(_)
            | WindowEvent::CursorMoved(_)
            | WindowEvent::CursorEntered(_)
            | WindowEvent::CursorLeft(_)
    )
}

/// `PreUpdate`, ahead of [`WindowEventSystems`], where bevy splits the window's stream into the
/// typed messages and moves the window's cursor: while the frame is held keep the input off the
/// stream, and on the first frame shown put it back ahead of what arrived since, so every reader
/// takes it once and in order. The held key tables are left as they stand, as the reference's are
/// until its pump runs.
///
/// bevy's keyboard pass applies a frame's keys and then releases everything on a focus loss
/// (`keyboard_input_system`), so the held input goes in up to its last loss, and what came after
/// the loss waits one more frame behind it.
fn defer_input_through_the_hold(
    hold: Res<PresentHold>,
    mut deferred: ResMut<HeldInput>,
    stream: Option<ResMut<Messages<WindowEvent>>>,
    window: Query<(Entity, &Window), With<PrimaryWindow>>,
) {
    let Some(mut stream) = stream else {
        return;
    };
    let deferred = &mut *deferred;
    if !hold.held && deferred.held.is_empty() {
        deferred.cursor.clear(&stream);
        return;
    }
    let mut fresh: Vec<WindowEvent> = deferred.cursor.read(&stream).cloned().collect();
    stream.clear();
    if hold.held {
        deferred.held.extend(fresh.extract_if(.., |e| is_input(e)));
    } else {
        if !std::mem::take(&mut deferred.behind_a_loss) {
            one_move_to_the_live_cursor(&mut deferred.held, &fresh, window.single().ok());
        }
        let lost = deferred
            .held
            .iter()
            .rposition(|e| matches!(e, WindowEvent::KeyboardFocusLost(_)));
        if let Some(lost) = lost {
            let mut after = deferred.held.split_off(lost + 1);
            after.extend(fresh.extract_if(.., |e| is_input(e)));
            stream.write_batch(std::mem::replace(&mut deferred.held, after));
            deferred.behind_a_loss = !deferred.held.is_empty();
        } else {
            stream.write_batch(deferred.held.drain(..));
        }
    }
    stream.write_batch(fresh);
    deferred.cursor.clear(&stream);
}

/// The reference's records each take the cursor when the window procedure queues them (`0x42dd00`
/// reads `GetCursorPos`), which is after the load, and the queued moves are one: so the held moves
/// give way to one move to where the cursor is now, ahead of the held records, which all take it.
/// A cursor that left the window last has no such place.
fn one_move_to_the_live_cursor(
    held: &mut Vec<WindowEvent>,
    fresh: &[WindowEvent],
    window: Option<(Entity, &Window)>,
) {
    let last = held.iter().chain(fresh).rev().find_map(|e| match e {
        WindowEvent::CursorMoved(m) => Some(Some(m.clone())),
        WindowEvent::CursorLeft(_) => Some(None),
        _ => None,
    });
    let live = last.unwrap_or_else(|| {
        let (window, at) = window.and_then(|(e, w)| Some((e, w.physical_cursor_position()?)))?;
        Some(RawCursorMoved {
            window,
            physical_position: at.as_dvec2(),
        })
    });
    held.retain(|e| !matches!(e, WindowEvent::CursorMoved(_)));
    if let Some(live) = live {
        held.insert(0, WindowEvent::CursorMoved(live));
    }
}

pub(super) fn build(app: &mut App) {
    let presents = Presents::default();
    app.insert_resource(presents.clone())
        .init_resource::<PresentHold>()
        .init_resource::<HeldInput>()
        .add_systems(PostUpdate, decide_present_hold)
        .add_systems(
            PreUpdate,
            defer_input_through_the_hold.before(WindowEventSystems),
        );
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .insert_resource(presents)
        .init_resource::<Acquired>()
        .init_resource::<Withheld>()
        .add_systems(
            ExtractSchedule,
            extract_resource::<PresentHold, RenderApp, ()>,
        )
        .add_systems(
            Render,
            (
                (note_acquired, withhold_present)
                    .chain()
                    .before(render_system),
                (count_presents, restore_withheld)
                    .chain()
                    .after(render_system),
            )
                .in_set(RenderSystems::Render),
        );
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::keyboard::{Key, KeyboardFocusLost, KeyboardInput};
    use bevy::input::mouse::MouseButtonInput;
    use bevy::input::ButtonState;
    use bevy::math::DVec2;
    use bevy::window::{WindowPlugin, WindowResized};

    fn key(state: ButtonState) -> WindowEvent {
        WindowEvent::KeyboardInput(KeyboardInput {
            key_code: KeyCode::KeyW,
            logical_key: Key::Character("w".into()),
            state,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
            timestamp: std::time::Duration::ZERO,
        })
    }

    /// bevy's window and input plugins with the hold ahead of them; the window is the one the
    /// plugin spawned.
    fn held_app() -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            bevy::input::InputPlugin,
            WindowPlugin::default(),
        ))
        .init_resource::<PresentHold>()
        .init_resource::<HeldInput>()
        .add_systems(
            PreUpdate,
            defer_input_through_the_hold.before(WindowEventSystems),
        );
        let window = app
            .world_mut()
            .query_filtered::<Entity, With<PrimaryWindow>>()
            .single(app.world())
            .expect("the plugin's window");
        (app, window)
    }

    fn hold(app: &mut App, held: bool) {
        app.world_mut().resource_mut::<PresentHold>().held = held;
    }

    fn moved(window: Entity, x: f64) -> WindowEvent {
        WindowEvent::CursorMoved(RawCursorMoved {
            window,
            physical_position: DVec2::new(x, 100.0),
        })
    }

    #[derive(Resource, Default)]
    struct Seen(Vec<ButtonState>);

    fn see(mut keys: MessageReader<KeyboardInput>, mut seen: ResMut<Seen>) {
        seen.0.extend(keys.read().map(|k| k.state));
    }

    fn take_seen(app: &mut App) -> Vec<ButtonState> {
        std::mem::take(&mut app.world_mut().resource_mut::<Seen>().0)
    }

    /// A key pressed under the hold and then an alt-tab: the focus loss arrives after the press,
    /// in order, so the key ends released, as the window's own order releases it.
    #[test]
    fn a_press_then_a_focus_loss_under_the_hold_ends_released() {
        let (mut app, _) = held_app();
        let pressed = |app: &App| {
            app.world()
                .resource::<ButtonInput<KeyCode>>()
                .pressed(KeyCode::KeyW)
        };

        hold(&mut app, true);
        app.world_mut().write_message(key(ButtonState::Pressed));
        app.update();
        app.world_mut()
            .write_message(WindowEvent::KeyboardFocusLost(KeyboardFocusLost));
        app.update();
        hold(&mut app, false);
        for _ in 0..3 {
            app.update();
        }
        assert!(
            !pressed(&app),
            "the press is released by the focus loss after it"
        );
    }

    /// A key pressed after the focus came back is held on the frame behind the loss, and stays
    /// pressed: the loss releases only what came before it.
    #[test]
    fn a_press_after_the_focus_loss_ends_pressed() {
        let (mut app, _) = held_app();
        hold(&mut app, true);
        for event in [
            key(ButtonState::Pressed),
            WindowEvent::KeyboardFocusLost(KeyboardFocusLost),
            key(ButtonState::Pressed),
        ] {
            app.world_mut().write_message(event);
        }
        app.update();
        hold(&mut app, false);
        for _ in 0..3 {
            app.update();
        }
        assert!(app
            .world()
            .resource::<ButtonInput<KeyCode>>()
            .pressed(KeyCode::KeyW));
    }

    /// The reference pumps no window message while its reload blocks (`0x42c9f0` runs only from
    /// the input step), and the next tick delivers all of them in order.
    #[test]
    fn input_through_a_held_frame_waits_and_arrives_in_order() {
        let (mut app, _) = held_app();
        app.init_resource::<Seen>().add_systems(Update, see);

        // A key pressed before the hold arrives at once.
        app.world_mut().write_message(key(ButtonState::Pressed));
        app.update();
        assert_eq!(take_seen(&mut app), [ButtonState::Pressed]);

        hold(&mut app, true);
        app.world_mut().write_message(key(ButtonState::Released));
        app.update();
        app.world_mut().write_message(key(ButtonState::Pressed));
        app.update();
        assert!(
            take_seen(&mut app).is_empty(),
            "nothing reaches a reader while the frame is held"
        );

        // The first shown frame delivers what waited, ahead of what arrived with it.
        hold(&mut app, false);
        app.world_mut().write_message(key(ButtonState::Released));
        app.update();
        assert_eq!(
            take_seen(&mut app),
            [
                ButtonState::Released,
                ButtonState::Pressed,
                ButtonState::Released
            ]
        );
        for _ in 0..3 {
            app.update();
        }
        assert!(take_seen(&mut app).is_empty(), "and delivers it once");
    }

    /// The window's stream waits through the hold, so the input records read from it (a move
    /// among them, whose walk would fire `OnEnter` under the frozen frame) are the first shown
    /// frame's, in arrival order. The held moves are one, to where the cursor is when the frame is
    /// shown, ahead of every held record; what arrives with that frame is as it came. The window's
    /// own state is not input, and passes.
    #[test]
    fn the_window_stream_waits_through_a_held_frame_and_takes_the_live_cursor() {
        #[derive(Resource, Default)]
        struct Streamed(Vec<String>);
        fn read(mut events: MessageReader<WindowEvent>, mut seen: ResMut<Streamed>) {
            seen.0.extend(events.read().filter_map(|e| match e {
                WindowEvent::CursorMoved(m) => Some(format!("move {}", m.physical_position.x)),
                WindowEvent::MouseButtonInput(b) => Some(format!("{:?}", b.state)),
                WindowEvent::WindowResized(_) => Some("resized".into()),
                _ => None,
            }));
        }
        let (mut app, window) = held_app();
        app.init_resource::<Streamed>().add_systems(Update, read);
        let press = WindowEvent::MouseButtonInput(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Pressed,
            window,
            timestamp: std::time::Duration::ZERO,
        });
        let resized = WindowEvent::WindowResized(WindowResized {
            window,
            width: 800.0,
            height: 600.0,
        });
        let seen =
            |app: &mut App| std::mem::take(&mut app.world_mut().resource_mut::<Streamed>().0);

        hold(&mut app, true);
        app.world_mut().write_message(moved(window, 1.0));
        app.world_mut().write_message(press.clone());
        app.update();
        app.world_mut().write_message(moved(window, 2.0));
        app.world_mut().write_message(resized);
        app.update();
        assert_eq!(
            seen(&mut app),
            ["resized"],
            "no record while the frame is held"
        );
        hold(&mut app, false);
        app.world_mut().write_message(moved(window, 50.0));
        app.update();
        assert_eq!(seen(&mut app), ["move 50", "Pressed", "move 50"]);
        app.update();
        assert!(seen(&mut app).is_empty(), "and delivers it once");
    }

    /// The pick and hover read the window's pointer; while the frame is held they read where it
    /// was on the last frame shown, as the reference's pick waits for the queued moves, and the
    /// first frame shown reads where it is now. No write asks for a warp of the OS cursor.
    #[test]
    fn the_pointer_the_pick_reads_holds_still_through_a_held_frame() {
        #[derive(Resource, Default)]
        struct Picked(Vec<Option<f32>>);
        fn pick(window: Single<&Window>, mut picked: ResMut<Picked>) {
            picked
                .0
                .push(window.physical_cursor_position().map(|p| p.x));
        }
        let (mut app, window) = held_app();
        app.init_resource::<Picked>().add_systems(Update, pick);

        app.world_mut().write_message(moved(window, 10.0));
        app.update();
        hold(&mut app, true);
        app.world_mut().write_message(moved(window, 20.0));
        app.update();
        app.world_mut().write_message(moved(window, 30.0));
        app.update();
        hold(&mut app, false);
        app.update();
        assert_eq!(
            app.world().resource::<Picked>().0,
            [Some(10.0), Some(10.0), Some(10.0), Some(30.0)],
            "no hover change until the frame is shown again"
        );
        assert_eq!(
            app.world_mut()
                .get_mut::<Window>(window)
                .unwrap()
                .internal
                .take_cursor_position_request(),
            None
        );
    }
}
