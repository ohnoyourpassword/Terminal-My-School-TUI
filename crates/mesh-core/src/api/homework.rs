use chrono::NaiveDate;

use crate::error::Result;
use crate::model::{Homework, HomeworkDto, HomeworksDto};

use super::client::{parse_url, MeshClient};

impl MeshClient {
    /// Домашние задания за диапазон дат.
    pub async fn homework(&self, from: NaiveDate, to: NaiveDate) -> Result<Vec<Homework>> {
        let session = self.session().await;
        let student_id = session.student_id()?;
        let from = from.format("%Y-%m-%d").to_string();
        let to = to.format("%Y-%m-%d").to_string();

        let mut url = parse_url(session.region.mobile("homeworks/short"))?;
        url.query_pairs_mut()
            .append_pair("student_id", &student_id.to_string())
            .append_pair("from", &from)
            .append_pair("to", &to)
            .append_pair("sort_column", "date")
            .append_pair("sort_direction", "asc");

        let dto: HomeworksDto = self.get_json(url).await?;
        let mut items: Vec<Homework> = dto
            .payload
            .unwrap_or_default()
            .into_iter()
            .map(HomeworkDto::into_homework)
            .collect();

        items.sort_by(|a, b| a.due.cmp(&b.due));
        Ok(items)
    }
}
