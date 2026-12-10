//! Prints `pid private_working_set_kb` for the given pids (scripts/measure.ps1 uses it instead of WMI's
//! performance classes, which can hang). Same numbers as Task Manager's "Memory" column.

fn main() {
    for arg in std::env::args().skip(1) {
        for pid in arg.split(',').filter_map(|s| s.trim().parse::<u32>().ok()) {
            if let Some(ws) = nook::procmon::private_ws(pid) {
                println!("{pid} {}", ws / 1024);
            }
        }
    }
}
