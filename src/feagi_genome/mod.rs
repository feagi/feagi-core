
pub mod basis;

pub mod data;
pub mod genome_worker;

#[cfg(all(test, feature = "burst-cpu"))]
mod tests;

/// Genome files that only tests of the brain server need
#[cfg(test)]
pub(crate) mod test_files {
    pub(crate) use super::data::genomes::file::tests::owned_file;
}
