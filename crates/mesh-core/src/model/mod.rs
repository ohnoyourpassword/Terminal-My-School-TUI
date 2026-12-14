mod homework;
mod loose;
mod marks;
mod profile;
mod schedule;

pub use homework::Homework;
pub use marks::{Mark, Subject};
pub use profile::{Child, Profile};
pub use schedule::Lesson;

pub(crate) use homework::{HomeworkDto, HomeworksDto};
pub(crate) use marks::{SubjectDto, SubjectsDto};
pub(crate) use profile::{join_name, ChildDto, ProfileDto};
pub(crate) use schedule::{EventDto, EventsResponse};
