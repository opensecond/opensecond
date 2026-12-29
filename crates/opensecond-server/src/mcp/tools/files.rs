//! `send_file`: a file on the server or a remote hut, shown in the chat with the assistant's
//! reply.

use serde::Deserialize;

use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::services::reply_files::{FileSource, attach_path};

/// Sends the owner a file with the reply.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SendFile;

/// `send_file`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct SendFileArgs {
    /// Absolute or ~/ path on the server or remote hut where your session runs (/tmp works too).
    #[garde(length(min = 1, max = 4096))]
    path: String,
    /// The task it belongs to (not used yet).
    #[serde(default)]
    #[garde(skip)]
    task_id: Option<i64>,
}

impl Tool for SendFile {
    type Args = SendFileArgs;

    fn name(&self) -> &'static str {
        "send_file"
    }

    fn description(&self) -> &'static str {
        "Show the owner a file in the chat: a picture, chart, screenshot, PDF or any document \
         on the machine where your session runs — works both on the server and on a remote hut \
         (files on a remote hut are pulled automatically over the runner connection). It goes \
         out with your reply (call it before you finish). Use an absolute path or a ~/ path \
         (including /tmp). Private files (secrets, key and token files, credentials, the \
         server's database), hidden files or folders, and paths with '..' are never sent."
    }

    async fn call(&self, ctx: &ToolContext, args: SendFileArgs) -> Result<ToolOutput, ToolError> {
        let _ = args.task_id;
        let source = match ctx.hut.as_deref() {
            Some(machine) => FileSource::Hut {
                machine,
                session: ctx.session.as_deref(),
            },
            None => FileSource::Local,
        };
        let attached = match attach_path(
            ctx.app.uploads(),
            Some(ctx.app.transfer()),
            source,
            &args.path,
            "send_file",
        )
        .await
        {
            Ok(attached) => attached,
            Err(why) => return Ok(ToolOutput::error(format!("Not sent: {why}"))),
        };
        let name = attached.attachment.file.name.clone();
        ctx.app
            .talk()
            .send_file_with_sources(ctx.room, attached.attachment, attached.sources);
        Ok(ToolOutput::text(format!(
            "Attached {name}; it goes out with your reply."
        )))
    }
}

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    use crate::plugins::tool_registry::CoreToolScope::AgentOptInRoom;
    reg.register_room_eager(SendFile, &[AgentOptInRoom]);
}
