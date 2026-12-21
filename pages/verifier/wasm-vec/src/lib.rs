// Only used by OpenVM's in-process memory meter, never across an ABI.
pub mod std_types {
    pub type RVec<T> = Vec<T>;
}
