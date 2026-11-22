use std::process::{Command, Stdio};
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};

fn startup(c: &mut Criterion) {
    let binary = env!("CARGO_BIN_EXE_vireo");
    c.bench_function("process_startup", |b| {
        b.iter(|| {
            let status = Command::new(binary)
                .arg("--startup-time")
                .stdout(Stdio::null())
                .status()
                .expect("vireo binary should spawn");
            assert!(status.success());
        });
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(5));
    targets = startup
}
criterion_main!(benches);
