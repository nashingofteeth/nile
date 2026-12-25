//! `nile serve` job presets: sequence defaults and explicit overrides.

mod common;

use common::{P, Sandbox};

#[cfg(unix)]
#[test]
fn job_submit_and_batch_follow_each_sequences_preset() {
    use std::io::BufReader;
    use std::os::unix::net::UnixStream;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    struct Guard(Option<Child>);
    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let sandbox = Sandbox::new();
    sandbox.base();
    sandbox.ok(&["sequence", "preset", "1", "max"]);
    sandbox.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Second", "--preset", "preview",
    ]);

    let socket = nle_store::state::session_socket_path(&sandbox.file(P));
    let server = Guard(Some(
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(sandbox.path())
            .args(["--project", P, "serve"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn nile serve"),
    ));
    let deadline = Instant::now() + Duration::from_secs(5);
    while UnixStream::connect(&socket).is_err() {
        assert!(
            Instant::now() < deadline,
            "server never bound {}",
            socket.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    let connect = || {
        let stream = UnixStream::connect(&socket).expect("connect");
        let write = stream.try_clone().expect("clone");
        nle_protocol::Client::new(BufReader::new(stream), write)
    };

    // Submit without `--preset`: the active sequence (#1) is max.
    let out = sandbox.file("preset-submit.mp4");
    let submit = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args([
            "--project",
            P,
            "job",
            "submit",
            "-o",
            &out.display().to_string(),
            "--crf",
            "30",
        ])
        .output()
        .expect("job submit");
    assert!(submit.status.success(), "{submit:?}");
    let job = {
        let mut client = connect();
        client.job(1).expect("job.get")
    };
    assert_eq!(
        job.export.preset,
        nle_core::ExportPreset::Max,
        "no --preset uses the sequence's stored tier"
    );
    {
        let mut client = connect();
        let _ = client.cancel_job(1);
    }

    // A batch without `--preset` gives each sequence its own tier.
    let dir = sandbox.file("preset-batch");
    let dir_arg = dir.display().to_string();
    let batch = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args([
            "--project",
            P,
            "job",
            "batch",
            "--output-dir",
            &dir_arg,
            "--crf",
            "30",
        ])
        .output()
        .expect("job batch");
    assert!(batch.status.success(), "{batch:?}");
    let mut client = connect();
    let mut tiers: Vec<(u32, nle_core::ExportPreset)> = client
        .jobs()
        .expect("job.list")
        .jobs
        .iter()
        .filter(|job| job.id != 1)
        .map(|job| (job.sequence, job.export.preset))
        .collect();
    tiers.sort_by_key(|(sequence, _)| *sequence);
    assert_eq!(
        tiers,
        vec![
            (1, nle_core::ExportPreset::Max),
            (2, nle_core::ExportPreset::Preview),
        ]
    );

    // An explicit `--preset` wins over the sequence's stored tier on submit.
    let explicit_out = sandbox.file("preset-explicit.mp4");
    let explicit_submit = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args([
            "--project",
            P,
            "job",
            "submit",
            "-o",
            &explicit_out.display().to_string(),
            "--preset",
            "preview",
            "--crf",
            "30",
        ])
        .output()
        .expect("explicit job submit");
    assert!(explicit_submit.status.success(), "{explicit_submit:?}");
    assert_eq!(
        client.job(4).expect("job.get").export.preset,
        nle_core::ExportPreset::Preview,
        "the flag overrode sequence #1's max tier"
    );

    // An explicit batch tier applies to every sequence, not its own default.
    let explicit_dir = sandbox.file("preset-batch-explicit");
    let explicit_dir_arg = explicit_dir.display().to_string();
    let explicit_batch = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args([
            "--project",
            P,
            "job",
            "batch",
            "--output-dir",
            &explicit_dir_arg,
            "--preset",
            "max",
            "--crf",
            "30",
        ])
        .output()
        .expect("explicit job batch");
    assert!(explicit_batch.status.success(), "{explicit_batch:?}");
    let explicit: Vec<(u32, nle_core::ExportPreset)> = client
        .jobs()
        .expect("job.list")
        .jobs
        .iter()
        .filter(|job| job.id >= 5)
        .map(|job| (job.sequence, job.export.preset))
        .collect();
    assert_eq!(
        explicit,
        vec![
            (1, nle_core::ExportPreset::Max),
            (2, nle_core::ExportPreset::Max),
        ],
        "the batch flag applied to both sequences"
    );

    for job in client.jobs().expect("job.list").jobs {
        if !job.state.is_terminal() {
            let _ = client.cancel_job(job.id);
        }
    }
    drop(server);
}
