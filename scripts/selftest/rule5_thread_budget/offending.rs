// Rule 5 -- one budget of threads: a pool sizing itself from the machine
// instead of taking its share of the app's `ThreadBudget` (issue #454).
pub fn spawn_pool() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}
