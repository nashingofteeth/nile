//! Packet-timestamp checks shared by the render behaviour tests.

use super::*;

impl Sandbox {
    /// The largest gap between consecutive video packet timestamps.
    pub fn max_pts_gap(&self, file: &str) -> f64 {
        let out = Command::new("ffprobe")
            .current_dir(self.path())
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "packet=pts_time",
                "-of",
                "csv=p=0",
                file,
            ])
            .output()
            .expect("spawn ffprobe");
        assert!(
            out.status.success(),
            "ffprobe pts {file}:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let mut times: Vec<f64> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| line.trim().parse().ok())
            .collect();
        times.sort_by(f64::total_cmp);
        times
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .fold(0.0, f64::max)
    }
}
