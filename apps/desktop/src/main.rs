#![forbid(unsafe_code)]
mod appearance;
mod brand;
mod file_filter;
mod folders;
mod search_input;
mod table_order;
mod typography;
mod view;
mod workspace;
fn main() {
    workspace::run();
}
