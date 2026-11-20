//! The app server's live and asynchronous question formats.
use super::*;

pub struct AsyncQuestion {
    pub title: String,
    pub options: Vec<String>,
}

pub fn async_questions(item: &Value) -> Vec<AsyncQuestion> {
    if item["delivery"] != "async" || !schedule::valid_id(strv(item, "id")) {
        return Vec::new();
    }
    entries(&item["questions"])
        .map(|value| AsyncQuestion {
            title: strv(value, "title").to_owned(),
            options: entries(&value["options"])
                .filter_map(Value::as_str)
                .filter(|label| !label.is_empty())
                .map(str::to_owned)
                .collect(),
        })
        .collect()
}

const REPLY_START: &str = "<send_user_message_question_reply>";
const REPLY_END: &str = "</send_user_message_question_reply>";

pub fn answer_key(item: &str, index: usize) -> String {
    json!(["request_user_input_async", item, index]).to_string()
}

pub fn decode_replies(body: &str) -> Option<Vec<(String, String)>> {
    let raw = body
        .trim()
        .strip_prefix(REPLY_START)?
        .strip_suffix(REPLY_END)?
        .trim();
    let records = serde_json::from_str::<Vec<Value>>(raw).ok()?;
    if records.is_empty() {
        return None;
    }
    records
        .iter()
        .map(|record| {
            let id = record["questionItemId"].as_str()?;
            let parts = serde_json::from_str::<Vec<Value>>(id).ok()?;
            let [tool, item, index] = parts.as_slice() else {
                return None;
            };
            if tool != "request_user_input_async" || !schedule::valid_id(item.as_str()?) {
                return None;
            }
            let key = answer_key(item.as_str()?, usize::try_from(index.as_u64()?).ok()?);
            Some((key, record["answer"].as_str()?.to_owned()))
        })
        .collect()
}

pub fn encode_replies(
    item: &str,
    questions: &[AsyncQuestion],
    answers: &HashMap<String, String>,
    submitted: &HashMap<String, String>,
) -> Option<String> {
    let rows = questions
        .iter()
        .enumerate()
        .filter(|(_, question)| !question.title.is_empty())
        .map(|(index, question)| (answer_key(item, index), question))
        .filter(|(key, _)| !submitted.contains_key(key))
        .map(|(key, question)| {
            Some(
                json!({"questionItemId":key,"question":question.title,"answer":answers.get(&key)?}),
            )
        })
        .collect::<Option<Vec<_>>>()?;
    (!rows.is_empty()).then(|| format!("{REPLY_START}\n{}\n{REPLY_END}\n", json!(rows)))
}

#[derive(Clone)]
pub struct Question {
    pub id: String,
    pub heading: String,
    pub text: String,
    pub choices: Vec<(String, String)>,
    pub allow_custom: bool,
    pub secret: bool,
}

pub fn parse(params: &Value) -> Vec<Question> {
    entries(&params["questions"])
        .filter_map(|value| {
            let id = value["id"].as_str().filter(|id| !id.is_empty())?;
            let text = value["question"].as_str().filter(|text| !text.is_empty())?;
            let choices = entries(&value["options"])
                .filter_map(|option| {
                    let name = option["label"].as_str().filter(|label| !label.is_empty())?;
                    Some((name.to_owned(), strv(option, "description").to_owned()))
                })
                .collect::<Vec<_>>();
            Some(Question {
                id: id.to_owned(),
                heading: strv(value, "header").to_owned(),
                text: text.to_owned(),
                allow_custom: choices.is_empty() || value["isOther"] == true,
                secret: value["isSecret"] == true,
                choices,
            })
        })
        .collect()
}

#[cfg(test)]
#[test]
fn structured_choices_keep_labels_and_custom_answer_flags() {
    let questions = parse(&json!({"questions":[{
        "id":"priority","header":"Priority","question":"Which should go first?",
        "options":[{"label":"Search","description":"Fix the search bar."},{"label":"Files","description":"Fix file previews."}]
    },{"id":"name","question":"What name?","isSecret":true}]}));
    assert_eq!(questions[0].id, "priority");
    assert_eq!(
        questions[0].choices[1],
        ("Files".into(), "Fix file previews.".into())
    );
    assert!(!questions[0].allow_custom && questions[1].allow_custom && questions[1].secret);
}
