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
            let vertical = if count == 2 { 1 } else { 2 };
            for (start, delta, hops) in [
                ((160, 80), (40, 0), 1),
                ((102, 80), (-40, 0), -1),
                ((70, 60), (0, 40), vertical),
                ((70, 107), (0, -40), -vertical),
                ((160, 60), (40, 40), 1 + vertical),
                ((102, 60), (-40, 40), -1 + vertical),
                ((160, 107), (40, -40), 1 - vertical),
                ((102, 107), (-40, -40), -1 - vertical),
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
