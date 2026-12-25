fn main() {
    for v in auceps_core::volumes::list() {
        println!("{v:#?}");
    }
}
