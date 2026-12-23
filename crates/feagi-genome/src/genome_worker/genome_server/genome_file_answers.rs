//! How the genome manager answers questions about genome files

use crate::basis::brain_region::BrainRegionID;
use crate::data::genomes::designer::GenomeDesigner;
use crate::data::genomes::storage::GenomeStorageLite;
use crate::genome_worker::genome_server::genome_file::{
    file_bytes, save_target, write_genome_file, GenomeFileAnswer, GenomeFileError, GenomeFileReply, GenomeFileRequest, GenomeFileResponder,
};
use crate::genome_worker::genome_server::genome_load::GenomeSource;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::sync::mpsc;

/// What the genome manager keeps for genome files
pub(crate) struct GenomeFiles {
    responder: Option<GenomeFileResponder>,
    /// Of the last upload or save
    file_name: String,
    /// The names of the files that helper threads have saved, or none for one that failed
    saved: (mpsc::Sender<Option<String>>, mpsc::Receiver<Option<String>>),
    /// How many files are being written
    saving: u32,
}

/// What a look for a question found
pub(crate) enum Asked {
    Nothing,
    Answered,
    /// For the genome manager to carry out
    Load {
        source: GenomeSource,
        file_name: Option<String>,
        reply: GenomeFileReply,
    },
    /// For the genome manager, which has a brain, to carry out
    Queue {
        source: GenomeSource,
        reply: GenomeFileReply,
    },
}

impl GenomeFiles {
    pub(crate) fn new(responder: Option<GenomeFileResponder>) -> Self {
        Self {
            responder,
            file_name: String::new(),
            saved: mpsc::channel(),
            saving: 0,
        }
    }

    /// Empty before an upload or a save
    pub(crate) fn file_name(&self) -> &str {
        &self.file_name
    }

    pub(crate) fn set_file_name(&mut self, file_name: String) {
        self.file_name = file_name;
    }

    pub(crate) fn is_saving(&self) -> bool {
        self.saving > 0
    }

    /// Answers the next question, if there is one. The copy of the genome is made here, between two edits, and the file is written
    /// on a thread of its own. Without a brain, the reason is given
    pub(crate) fn answer_next<FIQ: FeagiIndexQuantization>(&mut self, designer: Result<&GenomeDesigner<FIQ>, GenomeFileError>) -> Asked {
        if let Ok(name) = self.saved.1.try_recv() {
            self.saving -= 1;
            if let Some(name) = name {
                self.file_name = name;
            }
        }
        let Some(responder) = &self.responder else { return Asked::Nothing };
        let Ok(question) = responder.questions.try_recv() else {
            return Asked::Nothing;
        };
        let (request, reply) = question.into_parts();
        let (request, designer) = match (request, designer) {
            (GenomeFileRequest::Load { source, file_name }, _) => return Asked::Load { source, file_name, reply },
            (GenomeFileRequest::Queue { source }, Ok(_)) => return Asked::Queue { source, reply },
            (request, Ok(designer)) => (request, designer),
            (_, Err(error)) => {
                reply.send(GenomeFileAnswer::Failed(error));
                return Asked::Answered;
            }
        };
        match request {
            // Handled above
            GenomeFileRequest::Load { .. } | GenomeFileRequest::Queue { .. } => {}
            GenomeFileRequest::Give => give(designer.to_storage(), None, reply),
            GenomeFileRequest::GiveRegion { region } => give(designer.to_storage(), Some(region), reply),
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
                        return Asked::Answered;
                    }
                };
                let mut genome = designer.to_storage();
                if let Some(title) = genome_title {
                    genome.set_title(title);
                }
                let saved = self.saved.0.clone();
                let started = spawn("feagi-genome-save", move || {
                    let written = file_bytes(genome).and_then(|bytes| write_genome_file(&target, &bytes));
                    reply.send(match written {
                        Ok(()) => {
                            let name = target.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                            // Before the answer, so that whoever asks next is told the new name
                            let _ = saved.send(Some(name));
                            GenomeFileAnswer::Saved {
                                file_path: target.display().to_string(),
                            }
                        }
                        Err(error) => {
                            let _ = saved.send(None);
                            GenomeFileAnswer::Failed(error)
                        }
                    });
                });
                self.saving += u32::from(started);
            }
        }
        Asked::Answered
    }
}

/// Answers with the file of the genome, or of one region of it
fn give<FIQ: FeagiIndexQuantization>(genome: GenomeStorageLite<FIQ>, region: Option<BrainRegionID>, reply: GenomeFileReply) {
    spawn("feagi-genome-download", move || {
        let genome = match region {
            Some(region) => genome.into_region(&region).map_err(|_| GenomeFileError::UnknownRegion),
            None => Ok(genome),
        };
        reply.send(match genome.and_then(file_bytes) {
            Ok(bytes) => GenomeFileAnswer::File(bytes),
            Err(error) => GenomeFileAnswer::Failed(error),
        });
    });
}

/// A thread that isn't waited for. If the system refuses one, the work is dropped with its reply, which the asker is told of
fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> bool {
    let started = std::thread::Builder::new().name(name.to_string()).spawn(work);
    if let Err(error) = &started {
        feagi_basis::feagi_error!(
            feagi_basis::observability::component::GENOME,
            "A thread for a genome file can't be started. {error}"
        );
    }
    started.is_ok()
}
