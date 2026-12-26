//! FINAL.md D6, map and travel: the user waypoint (`map/Waypoint.cpp`), the sound handles
//! (`sound/Play.cpp`, `sound/Mute.cpp`), the direction targeting (`target/Nearest.cpp`) and
//! `InteractUnit` over game objects and corpses (`unit/Interact.cpp`).

use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::interact::{MouseoverObjectQuery, ObjectsInViewQuery};
use benilla_ui::script::pfui_host::sounds::{
    HandleState, HandledSource, SoundChannel, SoundHandleQuery,
};
use benilla_ui::script::{
    CallHost, CallTail, CorpsePlateQuery, ObjectPlate, ObjectPlateQuery, PlateAction, ScriptCall,
    SelectionRequest, SoundRequest, UiScript,
};

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script
}

/// A world with one herb node, one corpse and a sound that is still playing.
#[derive(Default)]
struct World {
    calls: Vec<ScriptCall>,
    mouseover: Option<u64>,
    playing: Option<u32>,
}

const HERB: u64 = 0xf110_0000_0b5a_0001;
const CORPSE: u64 = 0xf101_0000_0000_0002;

impl CallHost for World {
    fn apply(&mut self, _: &mut UiScript, call: ScriptCall) -> Option<CallTail> {
        self.calls.push(call);
        None
    }

    fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|_: &MouseoverObjectQuery| Some(self.mouseover))
            || ask.answer(|_: &ObjectsInViewQuery| Some(vec![(HERB, 25.0), (CORPSE, 4.0)]))
            || ask.answer(|q: &ObjectPlateQuery| {
                Some((q.0 == HERB).then(|| ObjectPlate {
                    name: "Peacebloom".into(),
                    lines: Vec::new(),
                }))
            })
            || ask.answer(|q: &CorpsePlateQuery| {
                Some((q.0 == CORPSE).then(|| Some("Bob".to_string())))
            })
            || ask.answer(|q: &SoundHandleQuery| {
                Some(if Some(q.0) == self.playing {
                    HandleState::Playing(0.5)
                } else {
                    HandleState::Over
                })
            })
    }
}

/// The clicks the calls handed the host, by guid.
fn clicked(world: &mut World) -> Vec<u64> {
    world
        .calls
        .drain(..)
        .filter_map(|call| match call {
            ScriptCall::PlateClick(c) if c.action == PlateAction::Interact => Some(c.guid),
            _ => None,
        })
        .collect()
}

/// A waypoint sets only on a map with a rect, reads back as a `UiMapPoint`, round-trips through
/// its hyperlink, fires `USER_WAYPOINT_UPDATED` on a set and on a clear that removed one, and
/// reads on another map of the same continent through the world point, never across continents.
#[test]
fn the_user_waypoint_sets_reads_links_and_clears() {
    let script = extended();
    let mut catalog = super::maps::Catalog::default();
    let zone = |area, map, rect| super::maps::MapArea {
        area,
        map,
        rect,
        ..Default::default()
    };
    let rect = |left, right, top, bottom| super::maps::Rect {
        left,
        right,
        top,
        bottom,
    };
    catalog
        .rows
        .insert(1, zone(12, 0, rect(100.0, 0.0, 100.0, 0.0)));
    catalog
        .rows
        .insert(2, zone(40, 0, rect(100.0, 50.0, 100.0, 50.0)));
    catalog.rows.insert(3, zone(0, 0, rect(0.0, 0.0, 0.0, 0.0)));
    catalog
        .rows
        .insert(4, zone(85, 1, rect(100.0, 50.0, 100.0, 50.0)));
    catalog.install(script.lua()).unwrap();
    script
        .run(
            r#"
      -- The ClassicAPI addon's vector, which the readers copy.
      Vector2DMixin = { GetXY = function(self) return self.x, self.y end }
      function CreateVector2D(x, y) return { x = x, y = y } end
      updates = 0
      local f = CreateFrame('Frame')
      f:RegisterEvent('USER_WAYPOINT_UPDATED')
      f:SetScript('OnEvent', function() updates = updates + 1 end)
      assert(C_Map.CanSetUserWaypointOnMap(12) and not C_Map.CanSetUserWaypointOnMap(-3))
      assert(not C_Map.HasUserWaypoint() and C_Map.GetUserWaypoint() == nil)
      C_Map.ClearUserWaypoint()
      assert(updates == 0, 'a clear with nothing set fires nothing')
      assert(C_Map.SetUserWaypoint({uiMapID = -3, position = CreateVector2D(0.5, 0.5)}) == false)
      assert(C_Map.SetUserWaypoint({uiMapID = 12, position = CreateVector2D(0.25, 0.25)}))
      assert(updates == 1 and C_Map.HasUserWaypoint())
      local p = C_Map.GetUserWaypoint()
      assert(p.uiMapID == 12 and p.position.x == 0.25 and p.position.y == 0.25)
      local link = C_Map.GetUserWaypointHyperlink()
      assert(link == '|cffffff00|Hworldmap:12:2500:2500|h[Map Pin Location]|h|r', link)
      local back = C_Map.GetUserWaypointFromHyperlink(link)
      assert(back.uiMapID == 12 and back.position.x == 0.25)
      local x, y = C_Map.GetUserWaypointPositionForMap(12):GetXY()
      assert(x == 0.25 and y == 0.25)
      local ox, oy = C_Map.GetUserWaypointPositionForMap(40):GetXY()
      assert(ox == 0.5 and oy == 0.5, 'the same continent reads through the world point')
      assert(C_Map.GetUserWaypointPositionForMap(85) == nil, 'another continent reads nil')
      C_Map.ClearUserWaypoint()
      assert(updates == 2 and not C_Map.HasUserWaypoint())
    "#,
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `C_Sound.PlaySound`'s sixth argument scales the sound's volume; a number below 0 or a value of
/// another type leaves it as it is, and the fifth, a priority, is taken and ignored.
#[test]
fn a_play_takes_its_volume() {
    let mut script = extended();
    script
        .hosted(&mut World::default(), |s| {
            s.run(
                r#"
            C_Sound.PlaySound(567, 'Master', false, false, nil, 0.25)
            C_Sound.PlaySound(567, 'Master', false, false, 5, 0)
            C_Sound.PlaySound(567, 'Master', false, false, nil, -1)
            C_Sound.PlaySound(567, 'Master', false, false, nil, {})
            C_Sound.PlaySound(567)
            "#,
            )
        })
        .unwrap();
    let volumes: Vec<_> = script
        .take_sounds()
        .into_iter()
        .filter_map(|request| match request {
            SoundRequest::Handled(play) => Some(play.volume),
            _ => None,
        })
        .collect();
    assert_eq!(volumes, [Some(0.25), Some(0.0), None, None, None]);
}

/// `C_Sound.PlaySound` queues a handled play and answers its handle; `IsPlaying` and the scaled
/// volume read the handle's state at the call; `StopSound` stops only a handle this VM gave; the
/// world tick's watch fires `SOUNDKIT_FINISHED` once for a play that asked for it; a muted file is
/// refused.
#[test]
fn sound_handles_play_stop_and_finish() {
    let mut script = extended();
    let mut world = World::default();
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            finished = {}
            local f = CreateFrame('Frame')
            f:RegisterEvent('SOUNDKIT_FINISHED')
            f:SetScript('OnEvent', function() table.insert(finished, arg1) end)
            ok, first = C_Sound.PlaySound(567, 'Master', true, true)
            assert(ok == true and type(first) == 'number')
            ok2, second = PlaySoundFile('Sound\\Interface\\iQuestComplete.wav', 'Music')
            assert(ok2 == true and second == first + 1)
            assert(C_Sound.PlaySound(0) == false)
            assert(not pcall(C_Sound.PlaySound))
            StopSound(second, 500)
            StopSound(999999)
            "#,
        )
        .unwrap();
    });
    let sounds = script.take_sounds();
    let handled: Vec<_> = sounds
        .iter()
        .filter_map(|r| match r {
            SoundRequest::Handled(h) => Some(h.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(handled.len(), 2, "{sounds:?}");
    assert_eq!(handled[0].source, HandledSource::Kit(567));
    assert_eq!(handled[0].channel, SoundChannel::Master);
    assert!(handled[0].no_duplicates);
    assert_eq!(
        handled[1].source,
        HandledSource::File("Sound\\Interface\\iQuestComplete.wav".into())
    );
    assert_eq!(handled[1].channel, SoundChannel::Music);
    let stops: Vec<_> = sounds
        .iter()
        .filter_map(|r| match r {
            SoundRequest::Stop { handle, fade_secs } => Some((*handle, *fade_secs)),
            _ => None,
        })
        .collect();
    assert_eq!(stops, vec![(handled[1].handle, 0.5)]);

    world.playing = Some(handled[0].handle);
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            assert(C_Sound.IsPlaying(first) and not C_Sound.IsPlaying(second))
            assert(C_Sound.GetSoundScaledVolume(first) == 0.5)
            assert(C_Sound.GetSoundScaledVolume(second) == nil)
            "#,
        )
        .unwrap();
        benilla_ui::script::pfui_host::sounds::frame(s.lua());
        s.run("assert(table.getn(finished) == 0, 'the second asked for no callback')")
            .unwrap();
    });
    world.playing = None;
    script.hosted(&mut world, |s| {
        benilla_ui::script::pfui_host::sounds::frame(s.lua());
        benilla_ui::script::pfui_host::sounds::frame(s.lua());
        s.run("assert(table.getn(finished) == 1 and finished[1] == first)")
            .unwrap();
    });

    script
        .run(
            r#"
            assert(MuteSoundFile('Sound\\Test\\D6Muted.ogg') == true)
            assert(UnmuteSoundFile('sound/test/d6muted.ogg') == true)
            assert(UnmuteSoundFile('Sound\\Test\\D6Muted.ogg') == false)
            MuteSoundFile('Sound\\Test\\D6Muted.ogg')
            "#,
        )
        .unwrap();
    assert!(benilla_ui::script::pfui_host::sounds::refuse(
        "SOUND/TEST/D6MUTED.OGG"
    ));
    assert!(!benilla_ui::script::pfui_host::sounds::refuse(
        "Sound\\Test\\D6Other.ogg"
    ));
    script
        .run("UnmuteSoundFile('Sound\\\\Test\\\\D6Muted.ogg')")
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `TargetDirectionEnemy` / `Friend` hand the scan the facing and angle; a non-number facing
/// raises its usage; `TargetDirectionFinished` releases the hold.
#[test]
fn direction_targeting_submits_its_scan() {
    let mut script = extended();
    let mut world = World::default();
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            TargetDirectionEnemy(1.5, 0.25)
            TargetDirectionFriend('2')
            assert(not pcall(TargetDirectionEnemy, 'north'))
            TargetDirectionFinished()
            "#,
        )
        .unwrap();
    });
    let requests: Vec<_> = world
        .calls
        .iter()
        .filter_map(|c| match c {
            ScriptCall::Select { request, .. } => Some(request.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        requests,
        vec![
            SelectionRequest::PfuiDirection {
                friend: false,
                facing: 1.5f32.to_bits(),
                angle: 0.25f32.to_bits(),
            },
            SelectionRequest::PfuiDirection {
                friend: true,
                facing: 2.0f32.to_bits(),
                angle: 0.0f32.to_bits(),
            },
            SelectionRequest::PfuiDirectionFinished,
        ]
    );
}

/// `InteractUnit("mouseover")` clicks whatever won the world pick, a game object included; a name
/// reaches game objects by their record's name and corpses by their owner's, the nearest first.
#[test]
fn interact_reaches_game_objects_and_corpses() {
    let mut script = extended();
    let mut world = World {
        mouseover: Some(HERB),
        ..Default::default()
    };
    script.hosted(&mut world, |s| {
        s.run("assert(InteractUnit('mouseover') == 1)").unwrap();
    });
    assert_eq!(clicked(&mut world), vec![HERB]);
    world.mouseover = None;
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            assert(InteractUnit('mouseover') == nil)
            assert(InteractUnit('peace') == 1)
            assert(InteractUnit('peace', 1) == nil)
            assert(C_PlayerInteractionManager.InteractUnit('Peacebloom', true) == true)
            assert(InteractUnit('bob', 1) == 1)
            "#,
        )
        .unwrap();
    });
    assert_eq!(clicked(&mut world), vec![HERB, HERB, CORPSE]);
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// The taxi map's catalog readers: every path, a path's points in index order, the route a slot
/// would fly, the direct hop or the search's chain, nothing for the current node, and the open
/// map's nodes under the catalog's names.
#[test]
fn taxi_paths_points_and_routes_read_the_catalog_and_the_slot() {
    use super::taxi::{Catalog, Node, Path, Point, TaxiSlot, TaxiSlotQuery};
    use benilla_ui::script::{TaxiMapHead, TaxiMapQuery, TaxiNodeQuery, TaxiNodeType, TaxiUiNode};

    struct Master;
    impl CallHost for Master {
        fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
            None
        }
        fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
            ask.answer(|_: &TaxiMapQuery| {
                Some(TaxiMapHead {
                    art: None,
                    nodes: 3,
                })
            }) || ask.answer(|q: &TaxiNodeQuery| {
                Some(Some(TaxiUiNode {
                    name: format!("Shown {}", q.0),
                    node_type: [
                        TaxiNodeType::Current,
                        TaxiNodeType::Reachable,
                        TaxiNodeType::Distant,
                    ][q.0],
                    pos: (0.25, 0.75),
                    ..Default::default()
                }))
            }) || ask.answer(|q: &TaxiSlotQuery| {
                Some(Some(match q.0 {
                    0 => TaxiSlot {
                        node: 26,
                        current: 26,
                        direct: false,
                        chain: Vec::new(),
                    },
                    1 => TaxiSlot {
                        node: 27,
                        current: 26,
                        direct: true,
                        chain: vec![26, 27],
                    },
                    _ => TaxiSlot {
                        node: 49,
                        current: 26,
                        direct: false,
                        chain: vec![26, 27, 49],
                    },
                }))
            })
        }
    }

    let mut script = extended();
    let mut catalog = Catalog::default();
    catalog.paths.insert(
        183,
        Path {
            from: 49,
            to: 26,
            cost: 120,
        },
    );
    catalog.points.insert(
        183,
        vec![
            Point {
                index: 1,
                pos: [2.0, 3.0, 4.0],
                map: 1,
            },
            Point {
                index: 0,
                pos: [7458.0, -2487.0, 462.0],
                map: 1,
            },
        ],
    );
    catalog.nodes.insert(
        27,
        Node {
            map: 1,
            pos: [0.0; 3],
            name: "Rut'theran Village, Teldrassil".into(),
            mount_horde: 0,
            mount_alliance: 0,
        },
    );
    catalog.install(script.lua()).unwrap();
    script
        .run(
            "Vector2DMixin = {}
             assert(next(C_TaxiMap.GetAllTaxiNodes()) == nil, 'no map open')",
        )
        .unwrap();
    script.hosted(&mut Master, |s| {
        s.run(
            r#"
            local nodes = C_TaxiMap.GetAllTaxiNodes(1439)
            assert(table.getn(nodes) == 3 and nodes[1].slotIndex == 1 and nodes[3].slotIndex == 3)
            assert(nodes[1].name == "Shown 0" and nodes[2].name == "Rut'theran Village, Teldrassil")
            assert(nodes[1].nodeID == 26 and nodes[2].nodeID == 27 and nodes[3].nodeID == 49)
            assert(nodes[1].state == 0 and nodes[2].state == 1 and nodes[3].state == 2)
            assert(nodes[2].position.x == 0.25 and nodes[2].position.y == 0.75)
            local paths = C_TaxiMap.GetTaxiPaths()
            assert(table.getn(paths) == 1 and paths[1].pathID == 183)
            assert(paths[1].fromNodeID == 49 and paths[1].toNodeID == 26 and paths[1].cost == 120)
            local points = C_TaxiMap.GetTaxiPathWaypoints(183)
            assert(table.getn(points) == 2 and points[1].x == 7458 and points[2].z == 4)
            assert(points[1].mapID == 1)
            assert(C_TaxiMap.GetTaxiPathWaypoints(184) == nil and C_TaxiMap.GetTaxiPathWaypoints(0) == nil)
            assert(C_TaxiMap.GetTaxiRoute(1) == nil, 'the current node')
            local direct = C_TaxiMap.GetTaxiRoute(2)
            assert(table.getn(direct) == 2 and direct[1] == 26 and direct[2] == 27)
            local chain = C_TaxiMap.GetTaxiRoute(3)
            assert(table.getn(chain) == 3 and chain[3] == 49)
            assert(C_TaxiMap.GetTaxiRoute(4) == nil and C_TaxiMap.GetTaxiRoute(0) == nil)
            "#,
        )
        .unwrap();
    });
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `gossip/Poi.cpp`: the marker names its id on any map row of its own map, `GetPoiInfo` only
/// where the point lands inside the row's rect, and both read nil with no marker, on another map,
/// for an id other than 1; a non-number raises the DLL's usage line.
#[test]
fn the_gossip_poi_reads_on_its_own_maps_and_inside_the_rect_only() {
    use benilla_ui::script::pfui_host::gossip_info::{GossipPoi, GossipPoiQuery};

    struct Guard(Option<GossipPoi>);
    impl CallHost for Guard {
        fn apply(&mut self, _: &mut UiScript, _: ScriptCall) -> Option<CallTail> {
            None
        }
        fn read_live(&mut self, ask: &mut LiveAsk<'_>) -> bool {
            ask.answer(|_: &GossipPoiQuery| Some(self.0.clone()))
        }
    }

    let mut script = extended();
    let mut catalog = super::maps::Catalog::default();
    let zone = |area, map, rect| super::maps::MapArea {
        area,
        map,
        rect,
        ..Default::default()
    };
    let rect = |left, right, top, bottom| super::maps::Rect {
        left,
        right,
        top,
        bottom,
    };
    catalog
        .rows
        .insert(1, zone(12, 0, rect(100.0, 0.0, 100.0, 0.0)));
    catalog
        .rows
        .insert(2, zone(40, 0, rect(100.0, 50.0, 100.0, 50.0)));
    catalog
        .rows
        .insert(4, zone(85, 1, rect(100.0, 50.0, 100.0, 50.0)));
    catalog.install(script.lua()).unwrap();
    script
        .run(
            r#"
      Vector2DMixin = { GetXY = function(self) return self.x, self.y end }
      function CreateVector2D(x, y) return { x = x, y = y } end
      local ok, err = pcall(C_GossipInfo.GetPoiForUiMapID, 'x')
      assert(not ok and string.find(err, 'GetPoiForUiMapID%(uiMapID%)'), err)
      ok, err = pcall(C_GossipInfo.GetPoiInfo, 12)
      assert(not ok and string.find(err, 'GetPoiInfo%(uiMapID, gossipPoiID%)'), err)
    "#,
        )
        .unwrap();
    let mut guard = Guard(None);
    script.hosted(&mut guard, |s| {
        s.run("assert(C_GossipInfo.GetPoiForUiMapID(12) == nil and C_GossipInfo.GetPoiInfo(12, 1) == nil)")
            .unwrap();
    });
    let mut guard = Guard(Some(GossipPoi {
        x: 20.0,
        y: 75.0,
        map: 0,
        icon: 7,
        flags: 1 << 9,
        name: "Stormwind Bank".into(),
    }));
    script.hosted(&mut guard, |s| {
        s.run(
            r#"
            assert(C_GossipInfo.GetPoiForUiMapID(12) == 1)
            assert(C_GossipInfo.GetPoiForUiMapID(40) == 1, 'same map, point off the rect')
            assert(C_GossipInfo.GetPoiForUiMapID(85) == nil, 'another map')
            local info = C_GossipInfo.GetPoiInfo(12, 1)
            assert(info.name == 'Stormwind Bank' and info.textureIndex == 7 and info.inBattleMap)
            assert(info.position.x == 0.25 and info.position.y == 0.8,
              info.position.x .. ',' .. info.position.y)
            assert(C_GossipInfo.GetPoiInfo(40, 1) == nil, 'outside 0..1')
            assert(C_GossipInfo.GetPoiInfo(12, 2) == nil, 'only id 1')
            assert(C_GossipInfo.GetPoiInfo(85, 1) == nil)
            "#,
        )
        .unwrap();
    });
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}
