use monopoly3d_lib::{game, render, scene};
use game::{Game, Kind, Phase};
use render::{Camera, Scene};

fn main() {
    let mut g = Game::new([Kind::Ai; 4], 4, 12345);
    let mut guard = 0;
    while g.phase != Phase::GameOver && g.turn_no < 40 && guard < 5000 { g.ai_next_action(); guard += 1; }
    let mut sc = Scene::new();
    scene::set_lang(g.language);
    scene::set_time(1.0);
    scene::build_scene(&mut sc, &g);
    println!("tris={} tex_tris={}", sc.tris.len(), sc.tex_tris.len());
    let cam = Camera::orbit([0.0, 0.0, 0.0], 14.5, 42.0, 28.0);
    for &(w, h) in &[(1280usize, 800usize), (2560, 1600)] {
        let mut fb = vec![0u32; w * h];
        let mut zbuf = vec![f32::MAX; w * h];
        render::render(&mut fb, &mut zbuf, &cam, &sc, scene::board_textures(), w, h); // warm
        let t = std::time::Instant::now();
        let n = 6;
        for _ in 0..n { render::render(&mut fb, &mut zbuf, &cam, &sc, scene::board_textures(), w, h); }
        println!("{}x{}: {:?} per frame", w, h, t.elapsed() / n);
    }
}
