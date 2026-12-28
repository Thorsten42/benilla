//! An M2's authored bounds ([`M2Bounds`]): the header sphere and box, and the Stand-sequence box
//! reads that size the selection ring, the chat bubble and the camera pivot.

use std::io::Cursor;

use anyhow::{Context, Result};
use benilla_bytes::ByteExt;
use benilla_m2::parse_m2;

use crate::Chain;

use super::model_name;

/// An M2's authored bounds and the reads sized from them, in model-local yards before the
/// placement scale.
#[derive(Clone, Copy, Debug)]
pub struct M2Bounds {
    /// The authored bounding-sphere radius; times the placement scale it is the reference's
    /// doodad radius `rec+0x68` (`0x6952a0`).
    pub sphere_radius: f32,
    /// The authored box; its centre is the sphere's.
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    /// The collision box's Z extent as the reference takes it for the camera pivot of a model
    /// without attachment 17 (`0x50cbfa`), second corner less first (header `+0xd0`, `0x713700`).
    /// The shipped models store the upper corner first, so it is negative and the pivot lands on
    /// its floor.
    pub collision_z: f32,
    /// The largest vertex distance from the model origin.
    pub vert_max_from_origin: f32,
    /// The selection ring's footprint: `sqrt(0.5 · sqrt(dx² + dy²))` over the Stand box's X and Y
    /// extents, the reference's living-unit ring input (`0x608e00`/`0x60aee0`); the ring's world
    /// radius is this × `OBJECT_FIELD_SCALE_X`. A model with no sequences uses the header box, and
    /// a box with zero X and Y extents takes [`DEGENERATE_RING_FOOTPRINT`].
    pub ring_footprint: f32,
    /// Model-space Z of attachment 17, the reference's follow-camera pivot height (`0x50ca90`:
    /// `feet + (attach17.z + 0.0972)·scale`); without one the camera uses
    /// [`Self::collision_z`].
    pub pivot_z: Option<f32>,
    /// The Stand box's Z extent, the chat bubble's anchor above the feet (times the scale, plus
    /// 0.7 yd): `0x4b0e38` calls `0x711a20`, which reads the MD20 file image with no bone matrix
    /// and returns `out+0x20 − out+0x14`. The overhead name instead uses `0x608640`, the live posed
    /// attachment, which bobs. The header box's Z for a model with no sequences.
    pub stand_box_z: f32,
    /// tortoise: the Stand box itself, `[min, max]` about the model's origin.
    pub stand_box: [[f32; 3]; 2],
    /// How far the camera pivot drops while swimming: Stand's box `max.z` less Swim's, and `0.0`
    /// without a Swim sequence. The reference adds the neck height (`attach17.z + 0.0972222`,
    /// `0x808ab0`) to three presets, near, far and swimming, `cam+0x11c`/`+0x120`/`+0x124`
    /// (`0x50cc0c`–`0x50cc2e`, built by `0x50ca90`), then lowers the swim one by
    /// `S · (box0.max.z − box42.max.z)` (`0x50ccf6`), and only when `0x711960` finds ids 0 and 42
    /// (`0x50cc67`–`0x50cd02`). `HumanMale.m2` drops `0.3882572` at scale 1.
    pub swim_pivot_drop: f32,
    /// How far the near preset drops in each stand state, by its byte 0 of `UNIT_FIELD_BYTES_1`: as
    /// the swim one, with the animation of the table `0x50d0cc` ([`STAND_STATE_ANIMS`]).
    pub posture_pivot_drops: [f32; 9],
    /// How far the near and far presets drop on a mount, whose animation replaces the stand state's
    /// (`0x50cbbb`, `0x50cde2`-`0x50ce03`).
    pub mounted_pivot_drop: f32,
    /// As a mount, model-space Z of attachment 0, which every preset of its rider gains
    /// (`0x50ce1f`-`0x50cf9e`).
    pub seat_z: Option<f32>,
    /// As a mount on a taxi, how far that seat sinks from Stand to Fly (`0x50ce62`-`0x50cf74`).
    pub fly_seat_drop: f32,
    /// The header's collision box (`MD20+0xD0`, `CM2Model::GetCollisionBox` `0x713700`).
    pub collision_min: [f32; 3],
    pub collision_max: [f32; 3],
}

impl M2Bounds {
    /// The camera pivot's height standing, about the neck: attachment 17's Z + 0.0972, else 0.9 of
    /// [`Self::collision_z`] (`0x50cbc7`-`0x50cc03`).
    pub fn camera_pivot_z(&self) -> f32 {
        self.pivot_z.map_or(0.9 * self.collision_z, |z| z + 0.0972)
    }
}

/// Read an M2's bounds from the chain, by model or doodad (`.mdx`/`.mdl`) path.
pub fn load_m2_bounds(chain: &mut Chain, raw_path: &str) -> Result<M2Bounds> {
    let path = model_name(raw_path);
    let bytes = chain
        .read_file(&path)
        .with_context(|| format!("reading M2 {path}"))?;
    parse_m2_bounds(&bytes).with_context(|| format!("parsing M2 bounds {path}"))
}

/// The ring footprint the reference stores for a box with zero X and Y extents: the writer
/// `0x60aee0` stores the literal 1.2 (`0x3f99999a`) into `[unit+0xcf0]` without running the
/// formula (`0x60af4f..0x60af67`). An `InvisibleStalker` body's sequence boxes are all zero, so
/// this is its ring; the ring also takes it for a unit with no model.
pub const DEGENERATE_RING_FOOTPRINT: f32 = 1.2;

/// Resolve an animation id to its `M2Sequence` index through the lookup (MD20 `0x24`/`0x28`, a
/// `u16` per id; sequences at `0x1c`/`0x20`). An id is not a record number: a chicken's record 0
/// is a flap and its Stand is index 2. `None` for an absent id (`0xffff`) or one out of range:
/// the reference's `0x711960` presence test folded into its `0x711a20` box query.
fn seq_index(bytes: &[u8], anim_id: usize) -> Option<usize> {
    let anim_count = bytes.u32_at(0x1c)? as usize;
    let lookup_count = bytes.u32_at(0x24)? as usize;
    let lookup_ofs = bytes.u32_at(0x28)? as usize;
    if anim_count == 0 || anim_id >= lookup_count {
        return None;
    }
    match bytes.u16_at(lookup_ofs.checked_add(anim_id * 2)?) {
        Some(i) if (i as usize) != 0xffff && (i as usize) < anim_count => Some(i as usize),
        _ => None,
    }
}

/// A sequence record's offset: stride `0x44` from MD20 `0x20`, its `CAaBox` min at `+0x24` and
/// max at `+0x30`.
fn seq_record(bytes: &[u8], idx: usize) -> Option<usize> {
    let anim_ofs = bytes.u32_at(0x20)? as usize;
    anim_ofs.checked_add(idx * 0x44)
}

/// The Stand record: animation id 0 through [`seq_index`], else record 0; `None` only when the
/// model has no sequences.
fn stand_record(bytes: &[u8]) -> Option<usize> {
    if bytes.u32_at(0x1c)? as usize == 0 {
        return None;
    }
    seq_record(bytes, seq_index(bytes, 0).unwrap_or(0))
}

/// One sequence box's `max.z`, `rec+0x38`: the `out+0x20` that `0x711a20` returns.
fn seq_max_z(bytes: &[u8], anim_id: usize) -> Option<f32> {
    let rec = seq_record(bytes, seq_index(bytes, anim_id)?)?;
    bytes.f32_at(rec + 0x38)
}

/// The Stand box's `(dx, dy, dz)`, the input the reference's living-unit ring is sized from
/// (`0x60aee0`); `None` without sequences. Z rides along because the chat bubble anchors on the
/// same box, so the ring and the bubble never read different animations.
fn stand_box(bytes: &[u8]) -> Option<(f32, f32, f32)> {
    let rec = stand_record(bytes)?;
    // The ring squares dx and dy, so an unsorted box is harmless.
    let dx = bytes.f32_at(rec + 0x30)? - bytes.f32_at(rec + 0x24)?;
    let dy = bytes.f32_at(rec + 0x34)? - bytes.f32_at(rec + 0x28)?;
    let dz = bytes.f32_at(rec + 0x38)? - bytes.f32_at(rec + 0x2c)?;
    Some((dx, dy, dz))
}

/// `AnimationData` id 42, Swim: the second box `0x50ca90` queries (`0x50ccde call 0x711a20`).
const SWIM_ANIM_ID: usize = 42;

/// The animation a stand state poses, by the jump table `0x50d0cc`: sit, sleep, the three chair
/// heights, dead and kneel. Standing, and the plain chair of state 2, have none.
const STAND_STATE_ANIMS: [Option<usize>; 9] = [
    None,
    Some(97),
    None,
    Some(100),
    Some(102),
    Some(103),
    Some(104),
    Some(6),
    Some(115),
];

/// `AnimationData` id 91, Mount, the rider's pose, and id 135, Fly, a taxi mount's.
const MOUNT_ANIM_ID: usize = 91;
const FLY_ANIM_ID: usize = 135;

/// How far the camera's pivot drops under animation `id`: Stand's box `max.z` less its own. 0
/// without either (`0x711960` at `0x50cc34`, `0x50cc43`, `0x50cc4f`); here Stand resolves through
/// [`stand_record`], the box the ring and the chat bubble read.
fn pivot_drop(bytes: &[u8], id: usize) -> f32 {
    let stand = stand_record(bytes).and_then(|rec| bytes.f32_at(rec + 0x38));
    match (stand, seq_max_z(bytes, id)) {
        (Some(stand), Some(posed)) => stand - posed,
        _ => 0.0,
    }
}

/// Read an in-memory M2's bounds, for the Bevy `AssetLoader`.
pub fn parse_m2_bounds(bytes: &[u8]) -> Result<M2Bounds> {
    let format =
        parse_m2(&mut Cursor::new(bytes)).map_err(|e| anyhow::anyhow!("parsing M2: {e}"))?;
    let model = format.model();
    let h = &model.header;
    let vert_max_from_origin = model
        .vertices
        .iter()
        .map(|v| {
            let p = v.position;
            (p.x * p.x + p.y * p.y + p.z * p.z).sqrt()
        })
        .fold(0.0_f32, f32::max);
    // The Stand box, or the header box for a model with no sequences (the reference's static path).
    let (rx, ry, rz) = stand_box(bytes).unwrap_or((
        h.bounding_box_max[0] - h.bounding_box_min[0],
        h.bounding_box_max[1] - h.bounding_box_min[1],
        h.bounding_box_max[2] - h.bounding_box_min[2],
    ));
    let ring_footprint = if rx == 0.0 && ry == 0.0 {
        DEGENERATE_RING_FOOTPRINT
    } else {
        (0.5 * (rx * rx + ry * ry).sqrt()).sqrt()
    };
    Ok(M2Bounds {
        sphere_radius: h.bounding_sphere_radius,
        bbox_min: h.bounding_box_min,
        bbox_max: h.bounding_box_max,
        collision_z: h.collision_box_max[2] - h.collision_box_min[2],
        vert_max_from_origin,
        ring_footprint,
        pivot_z: model.pivot_attach_z,
        stand_box_z: rz.max(0.0),
        stand_box: stand_record(bytes)
            .and_then(|rec| {
                let at = |i: usize| bytes.f32_at(rec + 0x24 + 4 * i);
                Some([[at(0)?, at(1)?, at(2)?], [at(3)?, at(4)?, at(5)?]])
            })
            .unwrap_or([h.bounding_box_min, h.bounding_box_max]),
        swim_pivot_drop: pivot_drop(bytes, SWIM_ANIM_ID),
        posture_pivot_drops: STAND_STATE_ANIMS.map(|id| id.map_or(0.0, |id| pivot_drop(bytes, id))),
        mounted_pivot_drop: pivot_drop(bytes, MOUNT_ANIM_ID),
        seat_z: model.seat_attach_z,
        fly_seat_drop: pivot_drop(bytes, FLY_ANIM_ID),
        collision_min: h.collision_box_min,
        collision_max: h.collision_box_max,
    })
}
