use crate::error::Result;
use crate::model::{Subject, SubjectDto, SubjectsDto};

use super::client::{parse_url, MeshClient};

impl MeshClient {
    /// Сводка по предметам: средний балл и последние оценки.
    pub async fn subjects(&self) -> Result<Vec<Subject>> {
        let session = self.session().await;
        let student_id = session.student_id()?;

        let mut url = parse_url(session.region.mobile("subject_marks/short"))?;
        url.query_pairs_mut()
            .append_pair("student_id", &student_id.to_string());

        let dto: SubjectsDto = self.get_json(url).await?;
        let mut subjects: Vec<Subject> = dto
            .payload
            .unwrap_or_default()
            .into_iter()
            .map(SubjectDto::into_subject)
            .collect();

        subjects.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(subjects)
    }
}
