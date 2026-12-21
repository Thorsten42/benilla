//! The movement file's lines, `Logs/WoWMovementLog-<the combat log's time>.txt`: every movement
//! message the client receives and the player's own, for replay tools. A ClassicAPI extension; no
//! Blizzard client writes one. The packets are read from their bodies as the client's own readers
//! read them, so a line carries what the wire carried.
//!
//! Lines (positions with two decimals, angles and speeds with four):
//! - `MOVEMENT_LOG_VERSION,1,BUILD_VERSION,<version>,MAP_ID,<map>` on open and after each loading
//!   screen;
//! - `GAME_TIME,timeOfDay,scale` after each header and each time the clock leaves the pace the
//!   last line set;
//! - `UNIT_MOVE,unitGUID,event,flags,time,x,y,z,facing,pitch,fallTime,jumpVelocity,jumpCos,
//!   jumpSin,jumpSpeed` for a relayed `MSG_MOVE_*` (the opcode's name without `MSG_MOVE_`), the
//!   player's own sends of the same opcodes, and `TELEPORT_ACK`;
//! - `UNIT_SPEED,unitGUID,type,speed`;
//! - `MONSTER_MOVE,unitGUID,transportGUID,splineID,flags,durationMs,facingType,faceX,faceY,faceZ,
//!   faceGUID,faceAngle,pointCount,x,y,z,...` and `MONSTER_STOP,unitGUID,transportGUID,splineID,
//!   x,y,z`.
//!
//! Follows ClassicAPI's `combatlog/Movement.cpp`.

use crate::combat_file::{guid_part, Context};

/// `MOVEMENT_LOG_VERSION`.
pub const VERSION: u32 = 1;

const MSG_MOVE_TELEPORT_ACK: u16 = 0xC7;
const SMSG_MONSTER_MOVE: u16 = 0xDD;
const SMSG_MONSTER_MOVE_TRANSPORT: u16 = 0x2AE;
const SMSG_COMPRESSED_MOVES: u16 = 0x2FB;

const MOVE_STOP: u8 = 1;
const FACE_POINT: u8 = 2;
const FACE_TARGET: u8 = 3;
const FACE_ANGLE: u8 = 4;
/// Spline flag: every point comes whole (`0x006018F0` tests it).
const SPLINE_WHOLE_POINTS: u32 = 0x200;

const MOVEFLAG_FALLING: u32 = 0x2000;
const MOVEFLAG_SWIMMING: u32 = 0x20_0000;
const MOVEFLAG_ONTRANSPORT: u32 = 0x200_0000;

/// The 30 relayed moves (`0x00603BB0`'s set), by their `MSG_MOVE_` names.
const MOVES: [(u16, &str); 30] = [
    (0xB5, "START_FORWARD"),
    (0xB6, "START_BACKWARD"),
    (0xB7, "STOP"),
    (0xB8, "START_STRAFE_LEFT"),
    (0xB9, "START_STRAFE_RIGHT"),
    (0xBA, "STOP_STRAFE"),
    (0xBB, "JUMP"),
    (0xBC, "START_TURN_LEFT"),
    (0xBD, "START_TURN_RIGHT"),
    (0xBE, "STOP_TURN"),
    (0xBF, "START_PITCH_UP"),
    (0xC0, "START_PITCH_DOWN"),
    (0xC1, "STOP_PITCH"),
    (0xC2, "SET_RUN_MODE"),
    (0xC3, "SET_WALK_MODE"),
    (0xC5, "TELEPORT"),
    (0xC9, "FALL_LAND"),
    (0xCA, "START_SWIM"),
    (0xCB, "STOP_SWIM"),
    (0xD9, "TOGGLE_COLLISION_CHEAT"),
    (0xDA, "SET_FACING"),
    (0xDB, "SET_PITCH"),
    (0xEC, "ROOT"),
    (0xED, "UNROOT"),
    (0xEE, "HEARTBEAT"),
    (0xF1, "KNOCK_BACK"),
    (0xF7, "HOVER"),
    (0x2AD, "TOGGLE_GRAVITY_CHEAT"),
    (0x2B0, "FEATHER_FALL"),
    (0x2B1, "WATER_WALK"),
];

/// `MSG_MOVE_SET_*_SPEED`: another player's speed (`0x00603AE0`'s set).
const RELAYED_SPEEDS: [(u16, &str); 6] = [
    (0xCD, "RUN"),
    (0xCF, "RUN_BACK"),
    (0xD1, "WALK"),
    (0xD3, "SWIM"),
    (0xD5, "SWIM_BACK"),
    (0xD8, "TURN_RATE"),
];

/// `SMSG_SPLINE_SET_*_SPEED`: a server-driven unit's speed (`0x00603C10`'s set).
const SPLINE_SPEEDS: [(u16, &str); 6] = [
    (0x2FE, "RUN"),
    (0x2FF, "RUN_BACK"),
    (0x300, "SWIM"),
    (0x301, "WALK"),
    (0x302, "SWIM_BACK"),
    (0x303, "TURN_RATE"),
];

/// `SMSG_FORCE_*_SPEED_CHANGE`: the player's own speed (in `0x00603F90`'s set).
const FORCED_SPEEDS: [(u16, &str); 6] = [
    (0xE2, "RUN"),
    (0xE4, "RUN_BACK"),
    (0xE6, "SWIM"),
    (0x2DA, "WALK"),
    (0x2DC, "SWIM_BACK"),
    (0x2DE, "TURN_RATE"),
];

fn name_of(table: &[(u16, &'static str)], opcode: u16) -> Option<&'static str> {
    table.iter().find(|(o, _)| *o == opcode).map(|(_, n)| *n)
}

/// Whether a received packet of this opcode can give a line: the net thread keeps only these.
pub fn received_opcode(opcode: u16) -> bool {
    matches!(
        opcode,
        MSG_MOVE_TELEPORT_ACK
            | SMSG_MONSTER_MOVE
            | SMSG_MONSTER_MOVE_TRANSPORT
            | SMSG_COMPRESSED_MOVES
    ) || [&MOVES[..], &RELAYED_SPEEDS, &SPLINE_SPEEDS, &FORCED_SPEEDS]
        .iter()
        .any(|t| name_of(t, opcode).is_some())
}

/// Whether a sent packet of this opcode gives a line: the relayed moves' opcodes.
pub fn sent_opcode(opcode: u16) -> bool {
    name_of(&MOVES, opcode).is_some()
}

/// A movement status (`0x0047EBA0`), as a `UNIT_MOVE` line's fields from flags on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub flags: u32,
    pub time: u32,
    pub position: [f32; 3],
    pub facing: f32,
    pub pitch: f32,
    pub fall_time: u32,
    pub jump: [f32; 4],
}

/// One line's facts, read off a packet.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Move {
        guid: u64,
        event: &'static str,
        status: Status,
    },
    Speed {
        guid: u64,
        kind: &'static str,
        speed: f32,
    },
    Monster {
        guid: u64,
        transport: u64,
        spline: u32,
        flags: u32,
        duration: u32,
        face_type: u8,
        face_point: [f32; 3],
        face_guid: u64,
        face_angle: f32,
        /// The start point, then the points as sent: whole, or the destination's packed offsets
        /// unpacked, the destination last.
        points: Vec<[f32; 3]>,
    },
    Stop {
        guid: u64,
        transport: u64,
        spline: u32,
        at: [f32; 3],
    },
}

/// A little-endian reader that reports a short packet as `None`.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|b| b[0])
    }
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }
    fn f32(&mut self) -> Option<f32> {
        self.take().map(f32::from_le_bytes)
    }
    fn point(&mut self) -> Option<[f32; 3]> {
        Some([self.f32()?, self.f32()?, self.f32()?])
    }
    /// A packed GUID: a mask byte, then one byte for each bit set.
    fn packed_guid(&mut self) -> Option<u64> {
        let mask = self.u8()?;
        let mut guid = 0u64;
        for i in 0..8 {
            if mask & (1 << i) != 0 {
                guid |= u64::from(self.u8()?) << (8 * i);
            }
        }
        Some(guid)
    }
    /// The movement status (`0x0047EBA0`): flags, time, x, y, z, facing; with `ONTRANSPORT` a
    /// transport GUID and offset (the position is the world's); with `SWIMMING` the pitch; the
    /// fall time; with `FALLING` four jump floats. A spline elevation, last, is not read.
    fn status(&mut self) -> Option<Status> {
        let flags = self.u32()?;
        let time = self.u32()?;
        let position = self.point()?;
        let facing = self.f32()?;
        if flags & MOVEFLAG_ONTRANSPORT != 0 {
            self.u64()?;
            for _ in 0..4 {
                self.f32()?;
            }
        }
        let pitch = if flags & MOVEFLAG_SWIMMING != 0 {
            self.f32()?
        } else {
            0.0
        };
        let fall_time = self.u32()?;
        let mut jump = [0.0; 4];
        if flags & MOVEFLAG_FALLING != 0 {
            for v in &mut jump {
                *v = self.f32()?;
            }
        }
        Some(Status {
            flags,
            time,
            position,
            facing,
            pitch,
            fall_time,
            jump,
        })
    }
}

/// The lines a received packet gives: none for one the file does not log or a short one; a
/// compressed batch gives each of its records' (`SMSG_COMPRESSED_MOVES` re-dispatches them).
pub fn received(opcode: u16, body: &[u8]) -> Vec<Line> {
    if opcode == SMSG_COMPRESSED_MOVES {
        return compressed(body).unwrap_or_default();
    }
    received_one(opcode, body).into_iter().collect()
}

/// `SMSG_COMPRESSED_MOVES`: a `u32` size, then deflated `[u8 size][u16 opcode][body]` records,
/// `size` counting the opcode.
fn compressed(body: &[u8]) -> Option<Vec<Line>> {
    let data = miniz_oxide::inflate::decompress_to_vec_zlib(body.get(4..)?).ok()?;
    let mut rest = data.as_slice();
    let mut lines = Vec::new();
    while let Some((&size, tail)) = rest.split_first() {
        let size = usize::from(size);
        let (op, tail) = tail.split_first_chunk::<2>()?;
        let body_len = size.checked_sub(2)?;
        let record = tail.get(..body_len)?;
        rest = &tail[body_len..];
        let op = u16::from_le_bytes(*op);
        if op != SMSG_COMPRESSED_MOVES {
            lines.extend(received_one(op, record));
        }
    }
    Some(lines)
}

fn received_one(opcode: u16, body: &[u8]) -> Option<Line> {
    let mut r = Reader(body);
    if opcode == SMSG_MONSTER_MOVE || opcode == SMSG_MONSTER_MOVE_TRANSPORT {
        return monster_move(opcode, &mut r);
    }
    if let Some(event) = name_of(&MOVES, opcode) {
        let guid = r.packed_guid()?;
        return Some(Line::Move {
            guid,
            event,
            status: r.status()?,
        });
    }
    if opcode == MSG_MOVE_TELEPORT_ACK {
        let guid = r.packed_guid()?;
        r.u32()?; // the counter the acknowledgement echoes
        return Some(Line::Move {
            guid,
            event: "TELEPORT_ACK",
            status: r.status()?,
        });
    }
    if let Some(kind) = name_of(&SPLINE_SPEEDS, opcode) {
        let guid = r.packed_guid()?;
        let speed = r.f32()?;
        return Some(Line::Speed { guid, kind, speed });
    }
    if let Some(kind) = name_of(&FORCED_SPEEDS, opcode) {
        let guid = r.packed_guid()?;
        r.u32()?; // the counter
        let speed = r.f32()?;
        return Some(Line::Speed { guid, kind, speed });
    }
    if let Some(kind) = name_of(&RELAYED_SPEEDS, opcode) {
        let guid = r.packed_guid()?;
        r.status()?;
        let speed = r.f32()?;
        return Some(Line::Speed { guid, kind, speed });
    }
    None
}

/// The player's own send of a relayed move's opcode: the status alone, for the active mover.
pub fn sent(opcode: u16, body: &[u8], mover: u64) -> Option<Line> {
    let event = name_of(&MOVES, opcode)?;
    Some(Line::Move {
        guid: mover,
        event,
        status: Reader(body).status()?,
    })
}

/// A monster move (`0x00603F00`, `0x006018F0`): a packed GUID, for the transport opcode a second
/// one, the start point, the spline id, a type byte; type 1 stops there; 2 adds a point, 3 a GUID,
/// 4 an angle; then the spline flags, the duration and a point count. With the whole-points flag
/// that many points follow whole; otherwise the destination whole and the count - 1 points before
/// it as packed offsets subtracted from it (`0x00602130`: 11, 11 and 10 signed bits, times 0.25).
fn monster_move(opcode: u16, r: &mut Reader) -> Option<Line> {
    let guid = r.packed_guid()?;
    let transport = if opcode == SMSG_MONSTER_MOVE_TRANSPORT {
        r.packed_guid()?
    } else {
        0
    };
    let start = r.point()?;
    let spline = r.u32()?;
    let face_type = r.u8()?;
    if face_type == MOVE_STOP {
        return Some(Line::Stop {
            guid,
            transport,
            spline,
            at: start,
        });
    }
    let mut face_point = [0.0; 3];
    let mut face_guid = 0;
    let mut face_angle = 0.0;
    match face_type {
        FACE_POINT => face_point = r.point()?,
        FACE_TARGET => face_guid = r.u64()?,
        FACE_ANGLE => face_angle = r.f32()?,
        _ => {}
    }
    let flags = r.u32()?;
    let duration = r.u32()?;
    let count = r.u32()?.max(1) as usize;
    if count > r.0.len() / 4 {
        return None;
    }
    let mut points = Vec::with_capacity(count + 1);
    points.push(start);
    if flags & SPLINE_WHOLE_POINTS != 0 {
        for _ in 0..count {
            points.push(r.point()?);
        }
    } else {
        let destination = r.point()?;
        for _ in 1..count {
            let packed = r.u32()? as i32;
            points.push([
                destination[0] - ((packed << 21) >> 21) as f32 * 0.25,
                destination[1] - ((packed << 10) >> 21) as f32 * 0.25,
                destination[2] - (packed >> 22) as f32 * 0.25,
            ]);
        }
        points.push(destination);
    }
    Some(Line::Monster {
        guid,
        transport,
        spline,
        flags,
        duration,
        face_type,
        face_point,
        face_guid,
        face_angle,
        points,
    })
}

fn fixed(line: &mut String, v: f32, decimals: usize) {
    line.push_str(&format!(",{v:.decimals$}"));
}

fn point(line: &mut String, p: &[f32; 3]) {
    for v in p {
        fixed(line, *v, 2);
    }
}

/// The text of a line, its GUIDs as the combat log writes them.
pub fn text(l: &Line, cx: &mut Context) -> String {
    match l {
        Line::Move {
            guid,
            event,
            status: s,
        } => {
            let mut line = String::from("UNIT_MOVE");
            guid_part(&mut line, *guid, cx);
            line.push(',');
            line.push_str(event);
            line.push_str(&format!(",0x{:x},{}", s.flags, s.time));
            point(&mut line, &s.position);
            fixed(&mut line, s.facing, 4);
            fixed(&mut line, s.pitch, 4);
            line.push_str(&format!(",{}", s.fall_time));
            for v in s.jump {
                fixed(&mut line, v, 4);
            }
            line
        }
        Line::Speed { guid, kind, speed } => {
            let mut line = String::from("UNIT_SPEED");
            guid_part(&mut line, *guid, cx);
            line.push(',');
            line.push_str(kind);
            fixed(&mut line, *speed, 4);
            line
        }
        Line::Stop {
            guid,
            transport,
            spline,
            at,
        } => {
            let mut line = String::from("MONSTER_STOP");
            guid_part(&mut line, *guid, cx);
            guid_part(&mut line, *transport, cx);
            line.push_str(&format!(",{spline}"));
            point(&mut line, at);
            line
        }
        Line::Monster {
            guid,
            transport,
            spline,
            flags,
            duration,
            face_type,
            face_point,
            face_guid,
            face_angle,
            points,
        } => {
            let mut line = String::from("MONSTER_MOVE");
            guid_part(&mut line, *guid, cx);
            guid_part(&mut line, *transport, cx);
            line.push_str(&format!(",{spline},0x{flags:x},{duration},{face_type}"));
            point(&mut line, face_point);
            guid_part(&mut line, *face_guid, cx);
            fixed(&mut line, *face_angle, 4);
            line.push_str(&format!(",{}", points.len()));
            for p in points {
                point(&mut line, p);
            }
            line
        }
    }
}

/// The header, on open and after each loading screen.
pub fn header(build: &str, map: i64) -> String {
    format!("MOVEMENT_LOG_VERSION,{VERSION},BUILD_VERSION,{build},MAP_ID,{map}")
}

/// `GAME_TIME,timeOfDay,scale`: the day phase the world lights by (0 midnight, 0.5 noon) and the
/// scale in game minutes per real second.
pub fn game_time(time_of_day: f32, scale: f32) -> String {
    format!("GAME_TIME,{time_of_day:.7},{scale:.7}")
}

/// A clock more than a game minute off the last line's pace was set.
pub const CLOCK_SLACK: f64 = 1.0 / 1440.0;

/// Whether the clock left the pace the last `GAME_TIME` line set: `last` is that line's time of day
/// and scale and the real milliseconds since; a changed scale always writes.
pub fn clock_moved(last: (f32, f32), elapsed_ms: u64, now: (f32, f32)) -> bool {
    if now.1 != last.1 {
        return true;
    }
    let paced = f64::from(last.0) + elapsed_ms as f64 * 0.001 * f64::from(last.1) / 1440.0;
    let mut off = f64::from(now.0) - paced;
    off -= (off + 0.5).floor(); // the shorter way round the day
    off.abs() >= CLOCK_SLACK
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat_file::{packed_template, Kind};

    fn with_cx(f: impl FnOnce(&mut Context)) {
        let mut template = |guid: u64, _: Kind| packed_template(guid);
        let aoe = |_: u32| false;
        let max_power = |_: u64, _: i64| 0;
        let mut cx = Context {
            map: 1,
            realm: "",
            template: &mut template,
            aoe: &aoe,
            max_power: &max_power,
            advanced: None,
        };
        f(&mut cx);
    }

    fn status_bytes(flags: u32, extra: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(flags.to_le_bytes());
        b.extend(1234u32.to_le_bytes());
        for v in [10.5f32, -20.25, 3.0, 1.5] {
            b.extend(v.to_le_bytes());
        }
        extra(&mut b);
        b
    }

    #[test]
    fn a_relayed_move_reads_its_status_and_names_its_opcode() {
        // Packed GUID 7: mask 0x01, byte 7. Falling: fall time, then the four jump floats.
        let mut body = vec![0x01, 0x07];
        body.extend(status_bytes(MOVEFLAG_FALLING | 0x1, |b| {
            b.extend(250u32.to_le_bytes());
            for v in [-7.9f32, 0.5, -0.5, 7.0] {
                b.extend(v.to_le_bytes());
            }
        }));
        let lines = received(0xBB, &body);
        with_cx(|cx| {
            assert_eq!(
                text(&lines[0], cx),
                "UNIT_MOVE,Player-0-00000007,JUMP,0x2001,1234,10.50,-20.25,3.00,1.5000,0.0000,250,\
                 -7.9000,0.5000,-0.5000,7.0000"
            );
        });
        // The player's own send: the status alone, for the mover.
        let own = status_bytes(0, |b| b.extend(0u32.to_le_bytes()));
        let line = sent(0xEE, &own, 9).unwrap();
        with_cx(|cx| {
            assert!(text(&line, cx).starts_with("UNIT_MOVE,Player-0-00000009,HEARTBEAT,0x0,1234,"));
        });
        assert!(received(0xBB, &body[..6]).is_empty());
    }

    #[test]
    fn a_monster_move_unpacks_its_offsets_before_the_destination() {
        let mut body = vec![0x03, 0x1B, 0x0A];
        for v in [1.0f32, 2.0, 3.0] {
            body.extend(v.to_le_bytes());
        }
        body.extend(77u32.to_le_bytes()); // spline id
        body.push(FACE_ANGLE);
        body.extend(1.25f32.to_le_bytes());
        body.extend(0x100u32.to_le_bytes()); // run mode, packed points
        body.extend(1500u32.to_le_bytes());
        body.extend(2u32.to_le_bytes()); // two points: one packed, the destination
        for v in [11.0f32, 12.0, 13.0] {
            body.extend(v.to_le_bytes());
        }
        // Offsets of 4, -8 and 2 quarter yards.
        let packed: u32 =
            (4u32 & 0x7FF) | (((-8i32 as u32) & 0x7FF) << 11) | ((2u32 & 0x3FF) << 22);
        body.extend(packed.to_le_bytes());
        let lines = received(SMSG_MONSTER_MOVE, &body);
        with_cx(|cx| {
            assert_eq!(
                text(&lines[0], cx),
                "MONSTER_MOVE,Player-0-00000A1B,0000000000000000,77,0x100,1500,4,0.00,0.00,0.00,\
                 0000000000000000,1.2500,3,1.00,2.00,3.00,10.00,14.00,12.50,11.00,12.00,13.00"
            );
        });
        let mut stop = vec![0x01, 0x05];
        for v in [1.0f32, 2.0, 3.0] {
            stop.extend(v.to_le_bytes());
        }
        stop.extend(9u32.to_le_bytes());
        stop.push(MOVE_STOP);
        let lines = received(SMSG_MONSTER_MOVE, &stop);
        with_cx(|cx| {
            assert_eq!(
                text(&lines[0], cx),
                "MONSTER_STOP,Player-0-00000005,0000000000000000,9,1.00,2.00,3.00"
            );
        });
    }

    #[test]
    fn a_compressed_batch_gives_each_record_and_speeds_read_their_kind() {
        let mut record = vec![0x01, 0x07];
        record.extend(5.5f32.to_le_bytes());
        let mut raw = vec![(record.len() + 2) as u8];
        raw.extend(0x2FEu16.to_le_bytes());
        raw.extend(&record);
        let mut body = (raw.len() as u32).to_le_bytes().to_vec();
        body.extend(miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6));
        let lines = received(SMSG_COMPRESSED_MOVES, &body);
        assert_eq!(
            lines,
            vec![Line::Speed {
                guid: 7,
                kind: "RUN",
                speed: 5.5
            }]
        );
        assert!(received_opcode(0x2FB) && received_opcode(0xEE) && !received_opcode(0x96));
    }

    #[test]
    fn the_clock_line_follows_a_set_not_its_own_pace() {
        // Real time: a minute of game time each real minute.
        let scale = 1.0 / 60.0;
        assert!(!clock_moved(
            (0.5, scale),
            60_000,
            (0.5 + 1.0 / 1440.0 * 0.5, scale)
        ));
        assert!(clock_moved((0.5, scale), 0, (0.75, scale)));
        assert!(clock_moved((0.5, scale), 0, (0.5, 1.0)));
        // Across midnight the shorter way round.
        assert!(!clock_moved((0.9999, scale), 0, (0.0001, scale)));
        assert_eq!(game_time(0.5, scale), "GAME_TIME,0.5000000,0.0166667");
    }
}
