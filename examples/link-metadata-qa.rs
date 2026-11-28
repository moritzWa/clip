//! Isolated, data-only metadata smoke check. Never reads the general pasteboard.
#[path = "../src/links.rs"]
mod links;
#[path = "../src/ocr.rs"]
mod ocr;
#[path = "../src/store.rs"]
mod store;
#[path = "../src/thumbnails.rs"]
mod thumbnails;
fn main() {
    assert_eq!(
        std::env::var("CLIP_VM_TEST").as_deref(),
        Ok("1"),
        "Use a synthetic HOME"
    );
    let url = std::env::args().nth(1).expect("URL");
    let expected = std::env::args().nth(2).expect("search term");
    let mut store = store::Store::open().unwrap();
    store.insert_text(&url, Some("Synthetic browser"));
    let worker = links::Worker::new(store::data_dir());
    let id = store.recent(1)[0].id.clone();
    worker.prioritize(&id, &url);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while store.search(&expected, 10).is_empty() {
        assert!(std::time::Instant::now() < end, "metadata search timed out");
        let _ = worker
            .results
            .recv_timeout(std::time::Duration::from_millis(100));
    }
    let link = store.link(&id).unwrap();
    assert_eq!(store.preview(&id).unwrap().text, url);
    assert!(!link.title.is_empty());
    println!(
        "PASS: fetched title {:?}; search {:?} finds original link; original paste unchanged; image={}, favicon={}",
        link.title,
        expected,
        !link.image_path.is_empty(),
        !link.icon_path.is_empty()
    );
}
