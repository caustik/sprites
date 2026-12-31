//! The same fixed-step physics runs on both sides of each crossing.

use sprites::{Action, Controls, Desktop, Gravity, Id, Network, Original, Peer, Scene, ScreenEdges, Sprite, Window};
use std::time::Duration;

fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

fn join(net: &mut Network, area: [i32; 4]) -> Peer {
    let peer = net.join(Desktop::new([area]).unwrap());
    net.scene_mut(peer).unwrap().set_gravity(Gravity::Off);
    peer
}

fn ring(count: usize) -> (Network, Vec<Peer>) {
    let mut net = Network::default();
    let peers = (0..count).map(|_| join(&mut net, [0, 0, 300, 200])).collect();
    (net, peers)
}

fn flick(scene: &mut Scene, sprite: &Sprite, start: (i32, i32), delta: (i32, i32), time: u64) -> Id {
    let id = scene.add(sprite, start, None, None);
    let (body, desktop) = scene.input(id).unwrap();
    body.press(start, ms(time));
    body.release((start.0 + delta.0, start.1 + delta.1), desktop, ms(time + 40));
    id
}

#[test]
fn every_edge_and_corner_follows_the_original_ring() {
    let pip = Original::Pip.load().unwrap();
    for count in 1..=8 {
        for index in 0..count {
            let up = if count == 2 { 1 } else { 2 };
            for (start, delta, hops) in [
                ((160, 80), (40, 0), 1),
                ((102, 80), (-40, 0), -1),
                ((70, 60), (0, 40), -up),
                ((70, 107), (0, -40), up),
                ((160, 60), (40, 40), 1 - up),
                ((102, 60), (-40, 40), -1 - up),
                ((160, 107), (40, -40), 1 + up),
                ((102, 107), (-40, -40), -1 + up),
            ] {
                let (mut net, peers) = ring(count);
                let from = peers[index];
                let id = flick(net.scene_mut(from).unwrap(), &pip, start, delta, 0);
                assert!(net.advance(ms(136)).is_empty());
                let events = net.advance(ms(144));
                let to = peers[(index as isize + hops).rem_euclid(count as isize) as usize];
                assert_eq!(events.len(), usize::from(from != to));
                if from != to {
                    assert_eq!(events[0].from, (from, id));
                    assert_eq!(events[0].to.0, to);
                    assert!(net.scene(from).unwrap().get(id).is_none());
                }
                let destination = net.scene(to).unwrap();
                let mut frames = destination.frames();
                let (visitor, _, _) = frames.next().unwrap();
                assert!(frames.next().is_none());
                assert_eq!(destination.stardust(visitor).is_some(), count == 1 || from != to);
            }
        }
    }
}

#[test]
fn the_online_floor_catches_falls_but_a_taskbar_drop_reaches_the_lower_neighbour() {
    let (mut net, peers) = ring(5);
    let window = Window { id: 1, solid: true, bounds: [16, 16, 284, 184] };
    for &peer in &peers {
        let scene = net.scene_mut(peer).unwrap();
        scene.set_gravity(Gravity::On);
        scene.set_screen_edges(ScreenEdges::WrapSides);
        scene.relayout(Desktop::from_displays([([0, 0, 300, 248], 200)]).unwrap().with_windows(vec![window]));
    }
    let home = peers[0];
    let id = net.scene_mut(home).unwrap().add(&Original::Pip.load().unwrap(), (120, 32), None, None);
    for time in (0..=800).step_by(40) {
        assert!(net.advance(ms(time)).is_empty());
    }
    assert_eq!(net.scene(home).unwrap().get(id).unwrap().position(), (120, 167));
    let (body, desktop) = net.scene_mut(home).unwrap().input(id).unwrap();
    body.press((138, 183), ms(800));
    body.drag((138, 212), desktop, ms(840));
    assert_eq!(body.position(), (120, 196));
    assert!(net.advance(ms(960)).is_empty());
    let (body, desktop) = net.scene_mut(home).unwrap().input(id).unwrap();
    body.release((138, 212), desktop, ms(960));
    assert_eq!(body.position(), (120, 196));
    assert!(net.advance(ms(1160)).is_empty());
    assert!((230..248).contains(&net.scene(home).unwrap().get(id).unwrap().position().1));
    let trip = net.advance(ms(1200));
    assert_eq!(trip.len(), 1);
    let (below, visitor) = trip[0].to;
    assert_eq!(below, peers[3]);
    let scene = net.scene(below).unwrap();
    let (x, y) = scene.get(visitor).unwrap().position();
    assert_eq!(x, 120);
    assert!(y < 0 && scene.stardust(visitor).is_some());
    for time in (1240..=1840).step_by(40) {
        assert!(net.advance(ms(time)).is_empty());
    }
    assert_eq!(net.scene(below).unwrap().get(visitor).unwrap().position(), (120, 167));

    // Throw the same character back up through the floor of the first desktop.
    let (body, desktop) = net.scene_mut(below).unwrap().input(visitor).unwrap();
    body.press((138, 183), ms(1840));
    body.release((138, 26), desktop, ms(1904));
    let trip = net.advance(ms(1944));
    assert_eq!(trip.len(), 1);
    assert_eq!(trip[0].to.0, home);
    let returned = trip[0].to.1;
    let y = net.scene(home).unwrap().get(returned).unwrap().position().1;
    assert!(y > 100);
    assert!(net.advance(ms(2008)).is_empty());
    assert!(net.scene(home).unwrap().get(returned).unwrap().position().1 < 167);
}

#[test]
fn the_last_pixel_allows_a_solo_drop_but_a_cancel_or_an_offline_grab_does_not() {
    let pip = Original::Pip.load().unwrap();
    for (online, cancel) in [(true, false), (true, true), (false, false)] {
        let mut scene = Scene::new(Desktop::new([[-300, -200, 0, 0]]).unwrap());
        scene.set_screen_edges(ScreenEdges::WrapSides);
        scene.advance_local(ms(0), online);
        let id = scene.add(&pip, (-140, -100), None, None);
        let (body, desktop) = scene.input(id).unwrap();
        body.press((-120, -80), ms(0));
        body.drag((-120, -1), desktop, ms(48));
        if cancel {
            body.cancel(desktop, ms(144));
        } else {
            body.release((-120, -1), desktop, ms(144));
        }
        scene.advance_local(ms(304), online);
        let y = scene.get(id).unwrap().position().1;
        if online && !cancel {
            assert!(y < -200 && scene.stardust(id).is_some());
        } else {
            assert_eq!(y, -33);
            assert!(scene.stardust(id).is_none());
        }
    }
}

#[test]
fn a_taskbar_and_a_window_top_give_the_same_slow_drag_and_release() {
    let pip = Original::Pip.load().unwrap();
    let ledge = 1032;
    let height = pip.dimensions().1 as i32;
    let trajectory = |desktop: Desktop, overlap: i32, grab: i32| {
        let mut scene = Scene::new(desktop);
        scene.set_screen_edges(ScreenEdges::WrapSides);
        scene.advance_local(ms(0), true);
        let id = scene.add(&pip, (120, 960), None, None);
        let (body, desktop) = scene.input(id).unwrap();
        body.press((138, 960 + grab), ms(0));
        let origin = ledge - height + overlap;
        for y in 964..=origin {
            body.drag((138, y + grab), desktop, ms((y - 960) as u64 * 2));
            assert_eq!(body.position(), (120, y));
        }
        body.release((138, origin + grab), desktop, ms(320));
        assert_eq!(body.position(), (120, origin));
        (320..=464)
            .step_by(8)
            .map(|time| {
                scene.advance_local(ms(time), true);
                assert!(scene.stardust(id).is_none());
                scene.get(id).unwrap().position().1
            })
            .collect::<Vec<_>>()
    };
    for overlap in [-1, 0, 1, 16, 32] {
        let screen = [0, 0, 3840, 1080];
        let window = Window { id: 1, solid: true, bounds: [0, ledge, 3840, 1080] };
        // Put the reference window well above its desktop's floor.
        let expected = trajectory(Desktop::new([[0, 0, 3840, 1200]]).unwrap().with_windows(vec![window]), overlap, 16);
        for grab in [2, 16, height - 1] {
            let actual = trajectory(Desktop::from_displays([(screen, ledge)]).unwrap(), overlap, grab);
            assert_eq!(actual, expected);
            let end = *actual.last().unwrap();
            if overlap <= 0 {
                assert_eq!(end, ledge - height);
            } else {
                assert!(end > ledge - height + overlap);
            }
        }
    }
}

#[test]
fn a_walker_can_leave_the_taskbar_and_fall_past_a_higher_ledge_on_arrival() {
    let mut net = Network::default();
    let [home, away] = [224, 200].map(|ledge| {
        let peer = net.join(Desktop::from_displays([([0, 0, 200, 248], ledge)]).unwrap());
        net.scene_mut(peer).unwrap().set_screen_edges(ScreenEdges::WrapSides);
        peer
    });
    let pip = Original::Pip.load().unwrap();
    let y = 224 - pip.dimensions().1 as i32;
    net.scene_mut(home).unwrap().add(&pip, (136, y), None, Some(7));
    let trip = (0..=3200).step_by(8).find_map(|t| net.advance(ms(t)).pop()).expect("walk off the side without a ledge hop");
    let (peer, visitor) = trip.to;
    assert_eq!(peer, away);
    assert_eq!(net.scene(away).unwrap().get(visitor).unwrap().position().1, y);
    assert!(net.advance(trip.at + ms(160)).is_empty());
    assert!(net.scene(away).unwrap().get(visitor).unwrap().position().1 > 200);
    assert_eq!(net.advance(trip.at + ms(256))[0].to.0, home);
}

#[test]
fn a_hovering_flyer_gets_no_artificial_push_from_a_taskbar_drop() {
    let wisp = Original::Wisp.load().unwrap();
    let mut scene = Scene::new(Desktop::from_displays([([0, 0, 300, 248], 200)]).unwrap());
    scene.set_screen_edges(ScreenEdges::WrapSides);
    scene.advance_local(ms(0), true);
    let id = scene.add(&wisp, (120, 80), None, None);
    scene.control(Some((id, Controls::default())));
    let (body, desktop) = scene.input(id).unwrap();
    body.press((136, 96), ms(0));
    body.drag((136, 212), desktop, ms(48));
    body.release((136, 212), desktop, ms(144));
    scene.advance_local(ms(344), true);
    assert_eq!(scene.get(id).unwrap().position(), (120, 196));
    assert!(scene.stardust(id).is_none());
}

#[test]
fn a_stacked_monitor_is_local_in_both_directions() {
    let mut net = Network::default();
    let home = net.join(Desktop::new([[0, -240, 300, 0], [0, 0, 300, 240]]).unwrap());
    let away = join(&mut net, [0, 0, 300, 200]);
    let scene = net.scene_mut(home).unwrap();
    scene.set_screen_edges(ScreenEdges::WrapSides);
    scene.set_gravity(Gravity::Off);
    let pip = Original::Pip.load().unwrap();
    let up = flick(scene, &pip, (62, 80), (0, -40), 0);
    let down = flick(scene, &pip, (192, -80), (0, 40), 0);
    assert!(net.advance(ms(160)).is_empty());
    let here = net.scene(home).unwrap();
    assert!(here.get(up).unwrap().position().1 < -33);
    assert!(here.get(down).unwrap().position().1 > 0);
    assert_eq!(net.scene(away).unwrap().frames().count(), 0);
}

#[test]
fn stardust_follows_the_crossing_at_any_refresh_rate_and_fades_while_pinned() {
    let pip = Original::Pip.load().unwrap();
    let visit = |refresh| {
        let (mut net, p) = ring(2);
        let home = net.scene_mut(p[0]).unwrap();
        let sent = flick(home, &pip, (160, 80), (40, 0), 0);
        assert!(home.stardust(sent).is_none());
        let away = net.scene_mut(p[1]).unwrap();
        away.set_auto_move(false);
        away.set_sprite_limit(1);
        for time in (0..288).step_by(refresh) {
            net.advance(ms(time));
        }
        net.advance(ms(288));
        let mut away = net.leave(p[1]).unwrap();
        let id = away.frames().next().unwrap().0;
        let (origin, trail) = away.stardust(id).unwrap();
        let (x, _) = away.get(id).unwrap().position();
        assert!(trail.enumerate_pixels().any(|(i, _, pixel)| origin.0 + (i as i32) < x && pixel[3] > 0));
        assert_eq!(away.frames().count(), 1);
        away.perform(id, Action::Physics);
        away.advance(ms(336));
        assert!(away.frames().next().unwrap().2.remaining.unwrap() < ms(50));
        let (_, fading) = away.stardust(id).unwrap();
        assert_ne!(fading, trail);
        assert!(fading.pixels().all(|p| p.0[..3].iter().all(|&c| c <= p[3])));
        away.advance(ms(1000));
        assert!(away.stardust(id).is_none());
        assert!(!away.in_motion());
        assert_eq!(away.get(id).unwrap().position().0, x);
        (origin, trail)
    };
    assert_eq!(visit(8), visit(33));
}

#[test]
fn a_fast_throw_keeps_visible_stars_behind_the_character_across_a_wide_screen() {
    let mut scene = Scene::new(Desktop::new([[0, 0, 3840, 1080]]).unwrap());
    scene.set_screen_edges(ScreenEdges::WrapSides);
    scene.set_gravity(Gravity::Off);
    let pip = Original::Pip.load().unwrap();
    let id = flick(&mut scene, &pip, (3560, 160), (100, 0), 0);
    for t in [200, 360, 510] {
        scene.advance_local(ms(t), true);
        let (x, _) = scene.get(id).unwrap().position();
        let ((left, _), trail) = scene.stardust(id).unwrap();
        // Count bright and dark details near the tail, well clear of Pip's own pixels.
        let mut bright = 0;
        let mut dark = 0;
        for (i, _, p) in trail.enumerate_pixels() {
            if (x - 140..x - 12).contains(&(left + i as i32)) && p[3] > 220 {
                bright += usize::from(p[1] > 180);
                dark += usize::from(p[1] < 130);
            }
        }
        assert!(bright > 20 && dark > 20, "at x={x}, {bright} bright and {dark} dark pixels");
    }
    assert!(scene.get(id).unwrap().position().0 > 800);
    scene.advance_local(ms(1000), true);
    assert!(scene.stardust(id).is_none());
}

#[test]
fn a_slow_custom_visitor_lights_the_edge_before_its_centre_is_visible() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("wisp.spr");
    std::fs::write(folder.path().join("lights.png"), include_bytes!("../examples/lights.png")).unwrap();
    let arrive = |factor: u32| {
        let mut data: serde_json::Value = serde_json::from_str(include_str!("../examples/wisp.spr")).unwrap();
        data["SPRITE_STATE_DEFAULT"]["sizeMultiplier"] = factor.to_string().into();
        std::fs::write(&path, data.to_string()).unwrap();
        let art = Sprite::load(&path).unwrap();
        let (mut net, p) = ring(1);
        let away = join(&mut net, [-120, -100, 0, 0]);
        net.scene_mut(away).unwrap().add(&art, (-120, -100), None, None);
        flick(net.scene_mut(p[0]).unwrap(), &art, (6, 150), (-5, 0), 0);
        let event = (8..=1200).step_by(8).find_map(|t| net.advance(ms(t)).pop()).unwrap();
        let (peer, id) = event.to;
        assert_eq!(peer, away);
        let scene = net.scene(away).unwrap();
        let ((x, y), trail) = scene.stardust(id).unwrap();
        assert!(scene.get(id).unwrap().position().0 + art.dimensions().0 as i32 / 2 > 0);
        assert!(
            trail
                .enumerate_pixels()
                .any(|(i, j, p)| { p[3] > 0 && (-20..0).contains(&(x + i as i32)) && (-100..0).contains(&(y + j as i32)) })
        );
        trail.pixels().filter(|p| p[3] > 0).count()
    };
    assert_eq!(arrive(1), arrive(2));
}

#[test]
fn a_fast_exit_clears_the_trail_even_on_a_local_wrap() {
    let (mut net, p) = ring(2);
    let pip = Original::Pip.load().unwrap();
    flick(net.scene_mut(p[0]).unwrap(), &pip, (160, 80), (40, 0), 0);
    let (_, id) = net.advance(ms(144))[0].to;
    let mut scene = net.leave(p[1]).unwrap();
    assert!(scene.stardust(id).is_some());
    scene.advance(ms(380));
    assert!(scene.get(id).unwrap().position().0 > 160);
    scene.advance(ms(488));
    assert!(scene.get(id).unwrap().position().0 < 0);
    assert!(scene.stardust(id).is_none());
}

#[test]
fn five_desktops_match_the_local_trajectory_and_animation_at_different_frame_rates() {
    let pip = Original::Pip.load().unwrap();
    let (mut net, peers) = ring(5);
    let mut local = Scene::new(Desktop::new([[0, 0, 300, 200]]).unwrap());
    local.set_screen_edges(ScreenEdges::Wrap);
    local.set_gravity(Gravity::Off);
    let launch = |scene: &mut Scene| flick(scene, &pip, (160, 80), (40, -7), 0);
    let reference = launch(&mut local);
    let mut active = (peers[0], launch(net.scene_mut(peers[0]).unwrap()));
    let mut visits = Vec::new();
    for time in (24..=2400).step_by(24) {
        for tick in [time - 16, time - 8, time] {
            local.advance(ms(tick));
        }
        for event in net.advance(ms(time)) {
            assert_eq!(event.from, active);
            active = event.to;
            visits.push(active.0);
        }
        let scene = net.scene(active.0).unwrap();
        let visitor = scene.get(active.1).unwrap();
        let expected = local.get(reference).unwrap();
        assert_eq!(visitor.position(), expected.position());
        assert_eq!(visitor.pose(), expected.pose());
        assert!(scene.frames().next().unwrap().2.image == local.frames().next().unwrap().2.image);
        assert_eq!(peers.iter().map(|&p| net.scene(p).unwrap().frames().count()).sum::<usize>(), 1);
    }
    assert!(peers.iter().all(|p| visits.contains(p)));
}

#[test]
fn leave_and_rejoin_during_a_throw_preserves_the_cast_and_clock() {
    let (mut net, p) = ring(5);
    let pip = Original::Pip.load().unwrap();
    flick(net.scene_mut(p[0]).unwrap(), &pip, (160, 80), (40, 0), 0);
    net.advance(ms(136));
    let offline = net.leave(p[1]).unwrap();
    assert_eq!(offline.frames().count(), 0);
    assert!(net.scene(p[1]).is_none());
    let replacement = join(&mut net, [0, 0, 300, 200]);
    assert_ne!(replacement, p[1]);
    let event = net.advance(ms(144))[0];
    assert_eq!(event.to.0, p[2]);
    let mut offline = net.leave(p[2]).unwrap();
    offline.advance(ms(200));
    assert_eq!(offline.get(event.to.1).unwrap().position(), (22, 80));
    assert!(net.advance(ms(200)).is_empty());
    flick(net.scene_mut(p[0]).unwrap(), &pip, (102, 80), (-40, 0), 200);
    assert_eq!(net.advance(ms(344))[0].to.0, replacement);
}

#[test]
fn custom_travel_uses_only_the_local_copy_in_the_destination_scene() {
    let path = std::path::Path::new("examples/wisp.spr");
    let (mut net, p) = ring(2);
    let a = Sprite::load_from_collection(path, "East").unwrap();
    let b = Sprite::load_from_collection(path, "West").unwrap();
    net.scene_mut(p[1]).unwrap().add(&b, (100, 15), None, None);
    flick(net.scene_mut(p[0]).unwrap(), &a, (160, 80), (40, 0), 0);
    let crossings = net.advance(ms(200));
    assert_eq!(crossings.len(), 1);
    let (peer, id) = crossings[0].to;
    assert_eq!(peer, p[1]);
    assert_eq!(net.scene(peer).unwrap().get(id).unwrap().sprite().collection(), Some("West"));
}

#[test]
fn matching_names_cannot_turn_local_packs_into_visitors() {
    let disk = Sprite::load("examples/pip.spr").unwrap();
    let named =
        Sprite::embedded("Pip.spr", include_bytes!("../examples/wisp.spr"), |_| Ok(include_bytes!("../examples/lights.png").to_vec()))
            .unwrap();
    for sprite in [disk, named] {
        let (mut net, p) = ring(2);
        let id = flick(net.scene_mut(p[0]).unwrap(), &sprite, (160, 80), (40, 0), 0);
        assert!(net.advance(ms(200)).is_empty());
        assert!(net.scene(p[0]).unwrap().get(id).is_some());
        assert_eq!(net.scene(p[1]).unwrap().frames().count(), 0);
    }
}

#[test]
fn closed_or_too_small_receivers_discard_the_throw() {
    let pip = Original::Pip.load().unwrap();
    for (width, edges) in [(300, ScreenEdges::Bounce), (24, ScreenEdges::Wrap)] {
        let (mut net, p) = ring(1);
        let target = join(&mut net, [0, 0, width, 200]);
        net.scene_mut(target).unwrap().set_screen_edges(edges);
        let id = flick(net.scene_mut(p[0]).unwrap(), &pip, (160, 80), (40, 0), 0);
        assert!(net.advance(ms(200)).is_empty());
        assert!(net.scene(p[0]).unwrap().get(id).is_none());
        assert_eq!(net.scene(target).unwrap().frames().count(), 0);
    }
}

#[test]
fn simultaneous_visitors_compete_for_the_last_slot() {
    let (mut net, p) = ring(3);
    let pip = Original::Pip.load().unwrap();
    net.scene_mut(p[1]).unwrap().set_sprite_limit(1);
    flick(net.scene_mut(p[0]).unwrap(), &pip, (160, 30), (40, 0), 0);
    let other = flick(net.scene_mut(p[2]).unwrap(), &pip, (102, 100), (-40, 0), 0);
    let events = net.advance(ms(200));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].to.0, p[1]);
    assert_eq!(net.scene(p[1]).unwrap().frames().count(), 1);
    assert!(net.scene(p[2]).unwrap().get(other).is_none());
}

#[test]
fn opposite_throws_pass_each_other_between_desktops() {
    let (mut net, p) = ring(2);
    let pip = Original::Pip.load().unwrap();
    flick(net.scene_mut(p[0]).unwrap(), &pip, (160, 80), (40, 0), 0);
    flick(net.scene_mut(p[1]).unwrap(), &pip, (102, 80), (-40, 0), 0);
    let events = net.advance(ms(200));
    assert_eq!(events.len(), 2);
    for event in events {
        let (peer, id) = event.to;
        assert_eq!(net.scene(peer).unwrap().get(id).unwrap().position(), (if peer == p[0] { 240 } else { 22 }, 80));
    }
}

#[test]
fn a_window_with_narrow_margins_cannot_send_visitors_straight_back() {
    let pip = Original::Pip.load().unwrap();
    for (start, delta, expected) in
        [((160, 80), (40, 0), 22), ((102, 80), (-40, 0), 3780), ((70, 60), (0, 40), 27), ((70, 107), (0, -40), 972)]
    {
        let mut net = Network::default();
        let from = join(&mut net, [0, 0, 300, 200]);
        let window = Window { id: 1, bounds: [16, 16, 3824, 1016], solid: true };
        let to = net.join(Desktop::new([[0, 0, 3840, 1032]]).unwrap().with_windows(vec![window]));
        let away = net.scene_mut(to).unwrap();
        away.set_gravity(Gravity::Off);
        if delta.0 != 0 {
            away.set_screen_edges(ScreenEdges::WrapSides);
        }
        flick(net.scene_mut(from).unwrap(), &pip, start, delta, 0);
        let arrivals = net.advance(ms(200));
        assert_eq!(arrivals.len(), 1);
        let (x, y) = net.scene(to).unwrap().get(arrivals[0].to.1).unwrap().position();
        assert_eq!(if delta.0 != 0 { x } else { y }, expected);
    }
}

#[test]
fn a_visitor_can_collect_at_the_receiving_edge_but_not_back_at_home() {
    let (mut net, p) = ring(2);
    let pip = Original::Pip.load().unwrap();
    let star = Original::Glint.load().unwrap();
    let home = net.scene_mut(p[0]).unwrap();
    let untouched = home.add(&star, (2, 88), None, None);
    flick(home, &pip, (160, 80), (40, 0), 0);
    let caught = net.scene_mut(p[1]).unwrap().add(&star, (2, 88), None, None);
    assert_eq!(net.advance(ms(200)).len(), 1);
    assert!(net.scene(p[0]).unwrap().get(untouched).is_some());
    assert!(net.scene(p[1]).unwrap().get(caught).is_none());
    assert_eq!(net.scene(p[1]).unwrap().frames().count(), 2); // Pip and the heart
}

#[test]
fn only_outer_edges_transfer_and_the_receiver_owns_the_landing() {
    let mut net = Network::default();
    let a = net.join(Desktop::new([[-150, 0, 0, 201], [0, 0, 150, 201]]).unwrap());
    let b = join(&mut net, [-500, -200, 100, 169]);
    let scene = net.scene_mut(a).unwrap();
    scene.set_gravity(Gravity::Off);
    let pip = Original::Pip.load().unwrap();
    flick(scene, &pip, (-80, 84), (40, 0), 0);
    assert!(net.advance(ms(176)).is_empty());
    let event = net.advance(ms(240))[0];
    assert_eq!(event.to.0, b);
    let scene = net.scene_mut(b).unwrap();
    assert_eq!(scene.get(event.to.1).unwrap().position(), (-528, -32));
    let floor = Window { id: 1, bounds: [-500, 50, 100, 80], solid: true };
    scene.relayout(Desktop::new([[-500, -200, 100, 169]]).unwrap().with_windows(vec![floor]));
    scene.set_gravity(Gravity::On);
    for t in [400, 560, 720] {
        net.advance(ms(t));
    }
    assert_eq!(net.scene(b).unwrap().get(event.to.1).unwrap().position().1, 17);
}

#[test]
fn keyboard_focus_does_not_travel_with_the_character() {
    let (mut net, p) = ring(2);
    let scene = net.scene_mut(p[0]).unwrap();
    scene.set_gravity(Gravity::On);
    scene.set_screen_edges(ScreenEdges::WrapSides);
    let other = net.scene_mut(p[1]).unwrap();
    other.set_gravity(Gravity::On);
    other.set_screen_edges(ScreenEdges::WrapSides);
    let scene = net.scene_mut(p[0]).unwrap();
    let pip = Original::Pip.load().unwrap();
    let id = scene.add(&pip, (262, 167), None, None);
    scene.control(Some((id, Controls { right: true, ..Default::default() })));
    let mut arrivals = Vec::new();
    for t in (80..=1200).step_by(80) {
        arrivals.extend(net.advance(ms(t)));
    }
    assert_eq!(arrivals.len(), 1);
    let visitor = net.scene(p[1]).unwrap().get(arrivals[0].to.1).unwrap();
    assert!(visitor.position().0 < 30);
}
