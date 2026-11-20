use super::*;
use crate::form::{self, Field};
use std::{
    io::{self, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};
pub fn request(id: &str, op: &str, data: Value) -> io::Result<Value> {
    let exe = std::env::current_exe()?;
    let shell = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| r"C:\Windows".into())
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut child = Command::new(shell)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("schedule.ps1"),
        ])
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(
        json!({"id":id,"op":op,"data":data,"exe":exe,"storage":paths::data_dir()?})
            .to_string()
            .as_bytes(),
    )?;
    let result = child.wait_with_output()?;
    if !result.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&result.stderr)
                .lines()
                .next()
                .unwrap_or("Windows Task Scheduler failed")
                .to_owned(),
        ));
    }
    serde_json::from_slice(&result.stdout).map_err(io::Error::other)
}
pub fn edit(app: &mut App) {
    let mut data = match request(&app.selected, "get", Value::Null) {
        Ok(v) => v,
        Err(e) => {
            app.info(&e.to_string());
            return;
        }
    };
    let existed = !data.is_null();
    if !existed {
        data = json!({"prompt":"","cadence":"Daily","time":"09:00","status":"Active"});
    }
    loop {
        let Some(v) = form::show(
            app.w,
            "Codex Lite scheduled task",
            vec![
                Field {
                    multiline: true,
                    ..Field::text("Instructions for this chat", strv(&data, "prompt"))
                },
                Field {
                    choices: &["Daily", "Hourly"],
                    ..Field::text("Repeat while signed in to Windows", strv(&data, "cadence"))
                },
                Field::text("Local start time (HH:mm)", strv(&data, "time")),
                Field {
                    choices: if existed {
                        &["Active", "Paused", "Remove"]
                    } else {
                        &["Active", "Paused"]
                    },
                    ..Field::text("Schedule", strv(&data, "status"))
                },
            ],
        ) else {
            return;
        };
        data = json!({"prompt":v[0].trim(),"cadence":v[1],"time":v[2].trim(),"status":v[3]});
        let remove = v[3] == "Remove";
        let valid = v[2].len() == 5
            && v[2].split_once(':').is_some_and(|(h, m)| {
                h.len() == 2
                    && m.len() == 2
                    && h.parse::<u8>().is_ok_and(|n| n < 24)
                    && m.parse::<u8>().is_ok_and(|n| n < 60)
            });
        if !remove && (v[0].trim().is_empty() || !valid) {
            unsafe {
                MessageBoxW(
                    app.w,
                    wide("Enter instructions and a time from 00:00 through 23:59.").as_ptr(),
                    wide("Scheduled task").as_ptr(),
                    MB_OK,
                );
            }
            continue;
        }
        if remove
            && unsafe {
                MessageBoxW(
                    app.w,
                    wide("Remove this Lite schedule?").as_ptr(),
                    wide("Scheduled task").as_ptr(),
                    MB_YESNO | MB_DEFBUTTON2,
                )
            } != IDYES
        {
            return;
        }
        match request(&app.selected, if remove { "delete" } else { "save" }, data) {
            Ok(_) => app.info(if remove {
                "Schedule removed"
            } else {
                "Schedule saved"
            }),
            Err(e) => app.info(&e.to_string()),
        };
        return;
    }
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub fn registered() -> io::Result<Vec<(String, Value)>> {
    let list = request("_list", "list", Value::Null)?;
    Ok(entries(&list)
        .filter_map(|row| {
            let id = row["id"].as_str().filter(|id| valid_id(id))?;
            Some((id.to_owned(), row["data"].clone()))
        })
        .collect())
}

pub fn edit_local(
    owner: H,
    prior: Option<(&str, &Value)>,
    preferred: &str,
    workspace: &str,
) -> io::Result<Option<String>> {
    let mut draft = if let Some((_, data)) = prior {
        data.clone()
    } else {
        json!({"name":"","prompt":"","workspace":workspace,"threadId":null,
            "status":"Active","cadence":"Daily","time":"09:00"})
    };
    let existing_target = prior.map_or("", |(id, data)| {
        if data.get("threadId").is_some() {
            strv(data, "threadId")
        } else {
            id
        }
    });
    let target = if existing_target.is_empty() {
        preferred
    } else {
        existing_target
    };
    let has_target = valid_id(target);
    let targets: &[_] = if has_target {
        &["New chat each run", "Continue this chat"]
    } else {
        &["New chat each run"]
    };
    let mut mode = if valid_id(existing_target) {
        targets[1]
    } else {
        targets[0]
    };
    if strv(&draft, "workspace").is_empty() {
        draft["workspace"] = json!(workspace);
    }
    loop {
        let Some(values) = form::show_themed(
            owner,
            if prior.is_some() {
                "Edit scheduled task"
            } else {
                "New scheduled task"
            },
            vec![
                Field::text("Name", strv(&draft, "name")),
                Field {
                    multiline: true,
                    ..Field::text("Instructions", strv(&draft, "prompt"))
                },
                Field {
                    choices: targets,
                    ..Field::text("Run mode", mode)
                },
                Field {
                    choices: &["Daily", "Weekdays", "Hourly"],
                    ..Field::text("Repeat", strv(&draft, "cadence"))
                },
                Field::text("Local time (HH:mm)", strv(&draft, "time")),
                Field {
                    choices: &["Active", "Paused"],
                    ..Field::text("Status", strv(&draft, "status"))
                },
            ],
        ) else {
            return Ok(None);
        };
        mode = if has_target && values[2] == targets[1] {
            targets[1]
        } else {
            targets[0]
        };
        let name = values[0].trim();
        let prompt = values[1].trim();
        let time = values[4].trim();
        draft = json!({"name":name,"prompt":prompt,"workspace":draft["workspace"],
          "threadId":if mode == "Continue this chat" {Some(target)} else {None},
          "cadence":values[3],"time":time,"status":values[5]});
        if name.is_empty() || prompt.is_empty() || !valid_time(time) {
            unsafe {
                MessageBoxW(
                    owner,
                    wide("Enter a name, instructions, and a time from 00:00 through 23:59.")
                        .as_ptr(),
                    wide("Scheduled task").as_ptr(),
                    MB_OK | MB_ICONWARNING,
                );
            }
            continue;
        }
        if mode == "New chat each run" {
            let chosen = workspace::pick(
                owner,
                strv(&draft, "workspace"),
                "Choose the workspace for each scheduled run",
            )
            .map_err(io::Error::other)?;
            let Some(folder) = chosen else { continue };
            draft["workspace"] = json!(folder);
        }
        let id = if let Some((id, _)) = prior {
            id.to_owned()
        } else {
            let guid =
                unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
            format!("task-{}", format!("{guid:?}").trim_matches(['{', '}']))
        };
        request(&id, "save", draft)?;
        return Ok(Some(id));
    }
}

fn valid_time(time: &str) -> bool {
    time.split_once(':').is_some_and(|(hour, minute)| {
        hour.len() == 2
            && minute.len() == 2
            && hour.bytes().all(|b| b.is_ascii_digit())
            && minute.bytes().all(|b| b.is_ascii_digit())
            && hour.parse::<u8>().is_ok_and(|n| n < 24)
            && minute.parse::<u8>().is_ok_and(|n| n < 60)
    })
}
