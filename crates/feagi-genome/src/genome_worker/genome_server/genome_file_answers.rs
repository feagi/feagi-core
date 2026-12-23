//! How the genome manager answers questions about genome files

use crate::data::genomes::designer::GenomeDesigner;
use crate::genome_worker::genome_server::genome_file::{
    file_bytes, save_target, write_genome_file, GenomeFileAnswer, GenomeFileError, GenomeFileRequest, GenomeFileResponder,
};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::sync::mpsc;

/// What the genome manager keeps for genome files
pub(crate) struct GenomeFiles {
    responder: Option<GenomeFileResponder>,
    /// Of the last save
    file_name: String,
    /// The names of the files that helper threads have saved
    saved: (mpsc::Sender<String>, mpsc::Receiver<String>),
}

impl GenomeFiles {
    pub(crate) fn new(responder: Option<GenomeFileResponder>) -> Self {
        Self {
            responder,
            file_name: String::new(),
            saved: mpsc::channel(),
        }
    }

    /// Empty before a save
    pub(crate) fn file_name(&self) -> &str {
        &self.file_name
    }

    /// Answers the next question, if there is one. Returns whether there was one. The copy of the genome is made here, between two
    /// edits, and the file is written on a thread of its own
    pub(crate) fn answer_next<FIQ: FeagiIndexQuantization>(&mut self, designer: &GenomeDesigner<FIQ>) -> bool {
        if let Ok(name) = self.saved.1.try_recv() {
            self.file_name = name;
        }
        let Some(responder) = &self.responder else { return false };
        let Ok(question) = responder.questions.try_recv() else { return false };
        let (request, reply) = question.into_parts();
        match request {
            GenomeFileRequest::Give => {
                let genome = designer.to_storage();
                spawn("feagi-genome-download", move || {
                    reply.send(match file_bytes(genome) {
                        Ok(bytes) => GenomeFileAnswer::File(bytes),
                        Err(error) => GenomeFileAnswer::Failed(error),
                    });
                });
            }
            GenomeFileRequest::Save {
                file_path,
                genome_title,
                genome_id,
            } => {
                let target = match genome_id {
                    Some(_) => Err(GenomeFileError::GenomeIdNotSupported),
                    None => save_target(file_path.as_deref(), responder.data_folder.as_deref()),
                };
                let target = match target {
                    Ok(target) => target,
                    Err(error) => {
                        reply.send(GenomeFileAnswer::Failed(error));
                        return true;
                    }
                };
                let mut genome = designer.to_storage();
                if let Some(title) = genome_title {
                    genome.set_title(title);
                }
                let saved = self.saved.0.clone();
                spawn("feagi-genome-save", move || {
                    let written = file_bytes(genome).and_then(|bytes| write_genome_file(&target, &bytes));
                    reply.send(match written {
                        Ok(()) => {
                            let name = target.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                            // Before the answer, so that whoever asks next is told the new name
                            let _ = saved.send(name);
                            GenomeFileAnswer::Saved {
                                file_path: target.display().to_string(),
                            }
                        }
                        Err(error) => GenomeFileAnswer::Failed(error),
                    });
                });
            }
        }
        true
    }
}

/// A thread that isn't waited for. If the system refuses one, the work is dropped with its reply, which the asker is told of
fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(error) = std::thread::Builder::new().name(name.to_string()).spawn(work) {
        feagi_basis::feagi_error!(
            feagi_basis::observability::component::GENOME,
            "A thread for a genome file can't be started. {error}"
        );
    }
}
