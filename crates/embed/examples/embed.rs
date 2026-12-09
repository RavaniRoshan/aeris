//! Minimal embedding example: load HTML with a script, click a button, save PNGs before and
//! after. Run: `cargo run -p aeris-embed --example embed -- out-dir`
fn save(img: &aeris_embed::Image, path: &std::path::Path) {
    let f = std::fs::File::create(path).unwrap();
    let mut e = png::Encoder::new(f, img.width, img.height);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()
        .unwrap()
        .write_image_data(&img.rgba)
        .unwrap();
}

fn main() {
    aeris_embed::run_renderer_if_requested();
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    let engine = aeris_embed::Engine::new().expect("engine");
    let mut view = engine.view(320, 120).expect("view");
    let f = view
        .load_html(
            "<title>Embedded</title><body style='margin:0'><button id=b style='width:320px;height:120px;font-size:24px'>Click me</button>\
             <script>document.getElementById('b').addEventListener('click', () => { document.body.style.background = 'rgb(23,108,101)'; document.getElementById('b').textContent = 'Clicked'; console.log('clicked'); });</script>",
            "about:blank",
        )
        .expect("load");
    println!("title: {}", f.title);
    let before = view.render().expect("render");
    save(&before, &out.join("embed-before.png"));
    let f = view.click(160.0, 60.0).expect("click");
    println!("console: {:?}", f.console);
    let after = view.render().expect("render");
    save(&after, &out.join("embed-after.png"));
    let changed = before
        .rgba
        .chunks(4)
        .zip(after.rgba.chunks(4))
        .filter(|(a, b)| a != b)
        .count();
    println!("embed: {changed} pixels changed");
    if changed == 0 {
        std::process::exit(1);
    }
    println!("embed: PASS");
}
