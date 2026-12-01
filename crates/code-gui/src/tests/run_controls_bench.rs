//! Window draw cost while scrolling a large Ruby source file (no tests: no run column) and a large spec (a run control
//! on every test line). It uses no run-control API, so the same probe measures a build without them.
//! Run with `LENZ_PERF_JSON=1 cargo test --release -p code-gui --features test-support run_controls_perf -- --ignored --nocapture`.
use super::*;

fn percentile(samples: &mut [f64], p: f64) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[((samples.len() - 1) as f64 * p).round() as usize]
}

/// Up to a minute of wall time: the probe also runs on a loaded machine.
fn wait(cx: &mut TestAppContext, f: &Fixture, done: impl Fn(&ReaderView) -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !f.view.read_with(cx, |v, _| done(v)) {
        assert!(std::time::Instant::now() < until, "did not settle");
        cx.run_until_parked();
        f.view.update(cx, |v, cx| v.poll(cx));
        std::thread::sleep(std::time::Duration::from_micros(200));
    }
}

#[gpui::test]
#[ignore = "release-mode performance probe; LENZ_PERF_JSON=1 prints its samples"]
fn run_controls_perf(cx: &mut TestAppContext) {
    let f = fixture(cx, None);
    let root = f.dir.path().join("proj");
    std::fs::create_dir_all(root.join("lib")).unwrap();
    std::fs::create_dir_all(root.join("spec")).unwrap();
    std::fs::write(root.join("Gemfile"), "\n").unwrap();
    // 3,002 lines each: 1,000 methods, and 1,000 examples in one group.
    let plain: String = (0..1000).map(|i| format!("  def m{i}\n    {i}\n  end\n")).collect();
    std::fs::write(root.join("lib/big.rb"), format!("class Big\n{plain}end\n")).unwrap();
    let examples: String = (0..1000).map(|i| format!("  it \"case {i}\" do\n    expect({i}).to eq {i}\n  end\n")).collect();
    std::fs::write(root.join("spec/big_spec.rb"), format!("RSpec.describe \"Big\" do\n{examples}end\n")).unwrap();
    f.view.update(cx, |v, cx| v.open_root(root.clone(), cx));
    wait(cx, &f, scanned);
    let mut v = visual(cx, &f);
    v.simulate_resize(size(px(1440.0), px(900.0)));
    let json = std::env::var_os("LENZ_PERF_JSON").is_some();
    for rel in ["lib/big.rb", "spec/big_spec.rb"] {
        f.view.update(&mut v, |r, cx| r.open(root.join(rel), cx));
        wait(cx, &f, |r| active_is(rel)(r) && r.session().state().highlights().is_some());
        for _ in 0..30 { draw(&mut v); }
        let mut samples = Vec::with_capacity(600);
        for k in 0..600usize {
            f.view.update(&mut v, |r, cx| r.dispatch(Command::Scroll(k * 37 % 2950), cx));
            let start = std::time::Instant::now();
            draw(&mut v);
            samples.push(start.elapsed().as_secs_f64() * 1e6);
        }
        let n = samples.len();
        let mean = samples.iter().sum::<f64>() / n as f64;
        let (median, p95) = (percentile(&mut samples, 0.5), percentile(&mut samples, 0.95));
        if json {
            println!("{{\"probe\":\"run_controls_perf\",\"workload\":\"{rel}\",\"draws\":{n},\"mean_us\":{mean:.1},\"median_us\":{median:.1},\"p95_us\":{p95:.1}}}");
        }
    }
}
