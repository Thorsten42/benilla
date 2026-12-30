//! tortoise: the icons the tracking functions of
//! [`benilla_ui::script::pfui_host::minimap_tracking`] switch on, drawn on the minimap over the
//! reference's own dots: the service NPCs by their `UNIT_NPC_FLAGS`, mailboxes, the target, the
//! focus and the raid marks. The VM holds the choice; this copies it once a frame, keeps it in
//! the character's file and draws inside the minimap's own pass.
//!
//! An icon shows for an object within the view radius on the ground plane, where the reference's
//! own dots cull in three dimensions: a flight master or a mailbox a floor up is what the icon is
//! asked to find.

use std::sync::{Mutex, PoisonError};

use bevy::math::Rect;
use bevy::prelude::*;

use benilla_assets::coords::bevy_to_wow;
use benilla_assets::{AssetSet, WorldAssets};
use benilla_protocol::EntityKind;
use benilla_ui::script::pfui_host::minimap_tracking::{self as host, BlipKind, TYPES};
use benilla_ui::script::UiScript;

use super::blips::{
    BlipBlock, BlipCtx, BlipName, MinimapBlipHover, TrackedCandidates, BLIP_BASIS_PX,
};
use crate::go_templates::GameObjectTemplates;
use crate::names::NameCache;
use crate::ui_pass::{UiQuad, UiQuads, UvRect};

/// `GAMEOBJECT_TYPE_MAILBOX`.
const GO_TYPE_MAILBOX: i32 = 19;
/// An icon's side on the 140.8-px basis the reference freezes its blip sizes against: the
/// tracking art, the vendor's coin, a raid mark.
const ICON_PX: f32 = 16.0;
const SMALL_ICON_PX: f32 = 11.0;
const MARK_PX: f32 = 14.0;
/// The hover block of a tracked icon, after the reference's dot categories 0 to 4.
const HOVER_BLOCK: BlipBlock = BlipBlock::Dot(5);

/// What the minimap pass draws: the VM's choice as of this frame, and each type's icon.
#[derive(Resource, Default)]
pub(crate) struct TrackedBlips {
    /// One flag per [`TYPES`] row.
    types: Vec<bool>,
    focus: Option<u64>,
    target: Option<u64>,
    icons: Vec<Option<Handle<Image>>>,
    /// The icons the last pass drew, for `C_Minimap.ListVisibleGUIDs`. Behind a lock, so the
    /// minimap pass only reads this resource.
    visible: Mutex<Vec<(u64, usize)>>,
}

impl TrackedBlips {
    fn any(&self) -> bool {
        self.types.iter().any(|on| *on)
    }
}

pub(super) fn register(app: &mut App) {
    app.add_systems(Startup, load_icons.after(AssetSet::Open))
        .add_systems(
            Update,
            // Ahead of the pass that draws off the copy. Only with the interface up: an add-on
            // hears of the restored choice, and a change waits in the VM until it is written.
            sync.in_set(crate::pfui::InputSnapshots)
                .run_if(crate::ui_script::ingame_ui_up)
                .before(super::emit_minimap),
        );
}

/// The types' icons, once: the add-on's own files and two stock textures. A type whose icon does
/// not load draws nothing.
fn load_icons(
    mut commands: Commands,
    world_assets: Option<ResMut<WorldAssets>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(mut assets) = world_assets else {
        return;
    };
    let icons = TYPES
        .iter()
        .map(|t| assets.sprite_texture(t.icon, &mut images))
        .collect();
    commands.insert_resource(TrackedBlips { icons, ..default() });
}

/// What [`sync`] remembers of one VM.
#[derive(Default)]
struct Seen {
    /// The character's file was read into this VM.
    restored: bool,
    generation: Option<u64>,
}

/// The character's file, one tracked type a line.
fn file_path(roster: Option<&crate::glue_session::roster::Roster>) -> Option<std::path::PathBuf> {
    let (realm, name) = crate::ui_macro::identity(roster?)?;
    crate::local_state::minimap_tracking_path(&realm, &name)
}

/// Carry the VM's choice to the pass that draws it, the character's file to a new VM, a change
/// the player made to the file, and the last pass's icons back for `ListVisibleGUIDs`.
fn sync(
    script: Option<NonSend<UiScript>>,
    roster: Option<Res<crate::glue_session::roster::Roster>>,
    selection: Option<Res<crate::target::Selection>>,
    blips: Option<ResMut<TrackedBlips>>,
    mut seen: Local<crate::ui_script::VmMemo<Seen>>,
) {
    let (Some(script), Some(mut blips)) = (script, blips) else {
        return;
    };
    let lua = script.lua();
    let seen = seen.get(&script);
    if !seen.restored {
        seen.restored = true;
        if let Some(path) = file_path(roster.as_deref()) {
            match std::fs::read_to_string(&path) {
                Ok(text) => host::restore(lua, text.lines()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => warn!("minimap tracking: cannot read {}: {e}", path.display()),
            }
        }
    }
    if let Some(names) = host::take_unsaved(lua) {
        if let Some(path) = file_path(roster.as_deref()) {
            let text: String = names.iter().map(|n| format!("{n}\n")).collect();
            if let Err(e) = crate::local_state::write_atomic(&path, &text) {
                warn!("minimap tracking: cannot write {}: {e}", path.display());
            }
        }
    }
    match host::changed_since(lua, seen.generation) {
        Some(now) => {
            seen.generation = Some(now.generation);
            blips.types = now.types;
            blips.focus = now.focus;
        }
        // A VM without the layer tracks nothing.
        None if seen.generation.is_none() && blips.any() => blips.types.clear(),
        None => {}
    }
    let target = selection.and_then(|s| s.guid);
    if blips.target != target {
        blips.target = target;
    }
    let visible =
        std::mem::take(&mut *blips.visible.lock().unwrap_or_else(PoisonError::into_inner));
    host::set_visible(lua, visible);
}

/// A raid mark's cell in the 4×4 atlas, mark 1 to 8.
fn mark_cell(mark: u8) -> [f32; 4] {
    let i = f32::from(mark.clamp(1, 8) - 1);
    let (c, r) = (i % 4.0, (i / 4.0).floor());
    [c / 4.0, (c + 1.0) / 4.0, r / 4.0, (r + 1.0) / 4.0]
}

/// What one object is, as the types ask.
struct Subject<'a> {
    guid: u64,
    kind: EntityKind,
    npc_flags: u32,
    dead: bool,
    title: Option<&'a str>,
    mailbox: bool,
    mark: u8,
}

/// Whether a tracked type marks this object.
fn marks(kind: BlipKind, subject: &Subject, target: Option<u64>, focus: Option<u64>) -> bool {
    let unit = matches!(subject.kind, EntityKind::Unit | EntityKind::Player);
    let npc = subject.kind == EntityKind::Unit && !subject.dead;
    match kind {
        BlipKind::Npc(flag) => npc && subject.npc_flags & flag != 0,
        BlipKind::VendorOf(words) => {
            npc && subject.npc_flags & host::NPC_FLAG_VENDOR != 0
                && subject.title.is_some_and(|t| host::title_holds(t, words))
        }
        BlipKind::Mailbox => subject.mailbox,
        BlipKind::Target => unit && target == Some(subject.guid),
        BlipKind::Focus => unit && focus == Some(subject.guid),
        BlipKind::RaidMark => unit && subject.mark != 0,
    }
}

/// Draw the tracked types' icons, a later type over an earlier one, and name the ones under the
/// cursor.
pub(super) fn emit(
    ctx: &BlipCtx,
    blips: &TrackedBlips,
    candidates: &TrackedCandidates,
    group: &crate::ui_party::GroupState,
    names: &NameCache,
    templates: &GameObjectTemplates,
    quads: &mut UiQuads,
    hover: &mut MinimapBlipHover,
) {
    let mut visible = Vec::new();
    if blips.any() {
        // (type, guid, rect, cell): gathered object by object, drawn type by type.
        let mut drawn: Vec<(usize, u64, Rect, [f32; 4])> = Vec::new();
        let mut hovered: Vec<(u64, BlipName)> = Vec::new();
        for (guid, net, tf, store) in candidates.iter() {
            let w = bevy_to_wow(tf.translation());
            let d = ((w[0] - ctx.wx).powi(2) + (w[1] - ctx.wy).powi(2)).sqrt();
            if d > ctx.radius_yd {
                continue;
            }
            let fields = store.map(|s| &s.0);
            let is_unit = net.kind == EntityKind::Unit;
            let subject = Subject {
                guid: guid.0,
                kind: net.kind,
                npc_flags: fields.filter(|_| is_unit).map_or(0, |f| f.unit_npc_flags()),
                dead: fields.is_some_and(|f| f.unit_is_dead()),
                title: fields
                    .filter(|_| is_unit)
                    .and_then(|f| f.object_entry())
                    .and_then(|entry| names.creature_subname(entry)),
                mailbox: net.kind == EntityKind::GameObject
                    && fields.is_some_and(|f| f.gameobject_type_id() == GO_TYPE_MAILBOX),
                mark: group.raid_target_index(guid.0),
            };
            let before = drawn.len();
            for (i, t) in TYPES.iter().enumerate() {
                if !blips.types.get(i).copied().unwrap_or(false)
                    || blips.icons.get(i).is_none_or(Option::is_none)
                    || !marks(t.kind, &subject, blips.target, blips.focus)
                {
                    continue;
                }
                let (px, cell) = match t.kind {
                    BlipKind::RaidMark => (MARK_PX, mark_cell(subject.mark)),
                    _ if t.small => (SMALL_ICON_PX, [0.0, 1.0, 0.0, 1.0]),
                    _ => (ICON_PX, [0.0, 1.0, 0.0, 1.0]),
                };
                let rect = Rect::from_center_size(
                    ctx.center + ctx.offset(w),
                    Vec2::splat(ctx.side * (px / BLIP_BASIS_PX)),
                );
                drawn.push((i, guid.0, rect, cell));
            }
            let over = ctx.cursor.is_some_and(|c| {
                drawn[before..]
                    .iter()
                    .any(|(_, _, rect, _)| rect.contains(c))
            });
            if over && !hover.names_unit(guid.0) {
                let name = match net.kind {
                    EntityKind::GameObject => store
                        .and_then(|s| templates.of(&s.0))
                        .map(|t| BlipName::Known(t.name.clone())),
                    _ => Some(BlipName::Unit(guid.0)),
                };
                if let Some(name) = name {
                    hovered.push((guid.0, name));
                }
            }
        }
        drawn.sort_by_key(|(i, ..)| *i);
        for (i, guid, rect, cell) in drawn {
            quads.overlays.push(UiQuad {
                rect,
                z_key: ctx.z,
                texture: blips.icons[i].clone(),
                uv: UvRect::from_tex_coords(cell),
                color: [1.0, 1.0, 1.0, ctx.alpha],
                ..default()
            });
            visible.push((guid, i));
        }
        for (_, name) in hovered {
            hover.push(HOVER_BLOCK, name, false);
        }
    }
    *blips.visible.lock().unwrap_or_else(PoisonError::into_inner) = visible;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subject(kind: EntityKind) -> Subject<'static> {
        Subject {
            guid: 7,
            kind,
            npc_flags: 0,
            dead: false,
            title: None,
            mailbox: false,
            mark: 0,
        }
    }

    fn kind_of(name: &str) -> BlipKind {
        TYPES[host::type_index(name).expect(name)].kind
    }

    #[test]
    fn a_service_icon_marks_a_living_npc_with_its_flag() {
        let mut innkeeper = subject(EntityKind::Unit);
        innkeeper.npc_flags = 0x80 | 0x4;
        assert!(marks(kind_of("innkeeper"), &innkeeper, None, None));
        assert!(marks(kind_of("vendor"), &innkeeper, None, None));
        assert!(!marks(kind_of("repair"), &innkeeper, None, None));
        innkeeper.dead = true;
        assert!(!marks(kind_of("innkeeper"), &innkeeper, None, None));
        // A player's field at the same offset is not an NPC's.
        let mut player = subject(EntityKind::Player);
        player.npc_flags = 0x80;
        assert!(!marks(kind_of("innkeeper"), &player, None, None));
    }

    #[test]
    fn a_vendor_kind_needs_the_flag_and_the_title() {
        let mut npc = subject(EntityKind::Unit);
        npc.title = Some("Reagent Vendor");
        assert!(
            !marks(kind_of("reagent vendor"), &npc, None, None),
            "no flag"
        );
        npc.npc_flags = host::NPC_FLAG_VENDOR;
        assert!(marks(kind_of("reagent vendor"), &npc, None, None));
        assert!(!marks(kind_of("ammunition"), &npc, None, None));
        npc.title = None;
        assert!(!marks(kind_of("reagent vendor"), &npc, None, None));
        assert!(marks(kind_of("vendor"), &npc, None, None));
    }

    #[test]
    fn target_focus_and_marks_go_by_the_guid() {
        let mut unit = subject(EntityKind::Player);
        assert!(marks(kind_of("target"), &unit, Some(7), None));
        assert!(!marks(kind_of("target"), &unit, Some(8), Some(7)));
        assert!(marks(kind_of("focus"), &unit, Some(8), Some(7)));
        assert!(!marks(kind_of("raid mark"), &unit, None, None));
        unit.mark = 8;
        assert!(marks(kind_of("raid mark"), &unit, None, None));
        let mut mailbox = subject(EntityKind::GameObject);
        mailbox.mailbox = true;
        mailbox.mark = 3;
        assert!(marks(kind_of("mailbox"), &mailbox, None, None));
        assert!(
            !marks(kind_of("raid mark"), &mailbox, None, None),
            "units only"
        );
    }

    /// The atlas reads left to right, top to bottom: the star first, the skull last.
    #[test]
    fn a_mark_s_cell_is_its_place_in_the_atlas() {
        assert_eq!(mark_cell(1), [0.0, 0.25, 0.0, 0.25]);
        assert_eq!(mark_cell(4), [0.75, 1.0, 0.0, 0.25]);
        assert_eq!(mark_cell(5), [0.0, 0.25, 0.25, 0.5]);
        assert_eq!(mark_cell(8), [0.75, 1.0, 0.25, 0.5]);
    }
}
