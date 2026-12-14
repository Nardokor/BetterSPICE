# Bug reports: the report service and the receiver

Help > Report a problem > **Send** (desktop app and web app) posts the report the user saw in the dialog to a small
Cloudflare Worker, `report.bspicesim.com` (`web/report/`). A receiver on the developer's PC (`tools/report-receiver/`)
fetches new reports every minute, saves each in its own folder, deletes it on the Worker and shows a Windows
notification. When the user typed an email address, the receiver also mails the whole report to the developer's own
inbox with Reply-To set to that address, so Reply answers the user (see "Report emails" below). The folder is written
either way. What users are told: [PRIVACY.md](PRIVACY.md#report-a-problem).

The same report goes from the command line, for users who work through `bspice` or an AI agent:

```
bspice report-problem --text report.md [--kind bug|suggestion] [--circuit test.bsc] [--contact <address>] [--log] [--send]
```

It prints every field that would be sent and sends nothing without `--send` or a typed yes at the prompt (no prompt
when stdin is not a terminal). The circuit, the app log and a contact address go only when given. It prints the report
number, or the reason it was not taken (exit 1). `build` is "command line". The MCP tool `report_problem` builds the
same body (`build` "MCP") and sends only after the user accepts the preview in an elicitation question
([AGENT_API.md](AGENT_API.md)). Both use the dialog's sender (bs-update `bugreport.rs`); `BS_REPORT_URL` points them at
a local test Worker.

```
app (Send) --POST /api/report--> Worker (D1: reports, report_files) <--GET/DELETE /api/owner/*, Bearer token-- receiver.py
                                                                                     |
                                                     D:\BetterSPICE Reports\<date>-<id>\  report.md, report.json, diagnostics.txt, circuit, screenshot, picture1-3
                                                                                     |  only when the user typed an email address
                                                     SMTP (Purelymail) --> the developer's inbox, Reply-To: the user
```

## Deploy the Worker (once)

All commands from the repository root, on the free plan. `WRANGLER_SEND_METRICS=false` keeps wrangler quiet.

1. Make the database and put its id into `web/report/wrangler.jsonc` (`database_id`):
   `npx wrangler@4 d1 create bspice-reports`
2. Apply the schema (again after any change to it; every statement is idempotent):
   `npx wrangler@4 d1 execute bspice-reports --remote --file=web/report/schema.sql --config web/report/wrangler.jsonc`
3. Set the two secrets (never in a file in git):
   - `npx wrangler@4 secret put IP_SALT --config web/report/wrangler.jsonc` (any long random text; the Worker refuses
     reports without it)
   - `npx wrangler@4 secret put OWNER_TOKEN --config web/report/wrangler.jsonc` (the receiver's token, 32 characters or
     more, for example the output of `python -c "import secrets; print(secrets.token_urlsafe(32))"`; the owner API answers
     503 without it)
4. Deploy: `npx wrangler@4 deploy --config web/report/wrangler.jsonc`. The custom domain `report.bspicesim.com` is made by
   the deploy (the `bspicesim.com` zone is on the same account).
5. Deploy the web app once more (`scripts/web/deploy-app.sh`): its `web/_headers` now allows `https://report.bspicesim.com`
   in `connect-src`, or the web app's Send is refused by the browser.
6. Check: `curl -s https://report.bspicesim.com/api/owner/reports -H "Authorization: Bearer <token>"` answers
   `{"reports":[]}`; without the header it answers 401.

Limits (`vars` in `wrangler.jsonc`): 6 MB a report (circuit 1 MB, screenshot 1.4 MB of base64, up to 3 pictures of 1.4 MB of base64 each), 10 reports a day per
address (IPv6 per /64), 300 a day in all, 300 MB stored at most, unfetched reports deleted after 30 days (daily cron).
Burst limits RL_REPORT (3 a minute per address) and RL_OWNER (60 a minute) use the Rate Limiting binding when the plan
has it. A report of the largest size takes about 3 ms of CPU to parse and check (`ui/tests/web-report-worker.test.mjs`),
inside the free plan's 10 ms.

## Suggestions and pictures (Help > Suggest a feature)

The same path carries suggestions: the body has `"kind": "suggestion"` (a body without `kind` is stored as `"bug"`, so
apps before 1.1.0 keep working) and `"pictures"`, at most 3 of `{type: image/png | image/jpeg, data: base64}`. The app shrinks
each picture below 1 MB first (D1 holds at most 2 MB a value and base64 adds a third); the Worker refuses a 4th picture, one
over 1.4 MB of base64, another type and bytes that are not a PNG or JPEG. Pictures are rows of `report_files` with kind
`picture1` to `picture3`; the owner list and one report show `kind` and `pictures`, and `GET /api/owner/reports/<id>/picture1`
(2, 3) returns `{type, data}`.

Folder the receiver writes for every report (suggestions included):

```
<date>-<id>/report.md        "- Kind: bug|suggestion", the text, version, system, contact, attached files
             report.json     the Worker's answer for the report: "kind": "bug"|"suggestion", "pictures": [{name, type, bytes}]
             diagnostics.txt empty for a suggestion
             <circuit>.bsc   when attached
             screenshot.png  (or .jpg) when the picture of the schematic was ticked
             picture1.png    picture1 to picture3, .png or .jpg, the pictures the user added
```

**Deploy order for 1.1.0 (the report database already exists):**

1. Migration, once, before the Worker: `npx wrangler@4 d1 execute bspice-reports --remote --file=web/report/migrations/0002-kind.sql --config web/report/wrangler.jsonc`
   (adds `reports.kind`, default `bug`; no data is removed or changed). Do not run it on a database made from the new
   `schema.sql`, which has the column already.
2. Worker: `npx wrangler@4 deploy --config web/report/wrangler.jsonc` (`MAX_REPORT_BYTES` is now 6000000).
3. The receiver needs no install step: the running scheduled task picks up `receiver.py` after a restart.
4. Check: `GET /api/owner/reports` lists `kind` and `pictures` for each report.

## Install the receiver on the developer's PC

1. Put the same OWNER_TOKEN in `%USERPROFILE%\.bspicesim\report-owner-token` (one line, nothing else). It is read only by
   the receiver and sent only to the Worker.
2. Try it once in a console: `python tools\report-receiver\receiver.py --once` (prints what it saved;
   `D:\BetterSPICE Reports` is the default folder, `--out` changes it).
3. Check the notification: `python tools\report-receiver\receiver.py --test-toast` shows a silent test notification; click
   it and the reports folder opens in Explorer.
4. Keep it running with a scheduled task, as the analytics dashboard does (a second copy exits at once, so the task can
   start it every 5 minutes):

   ```powershell
   $py = (Get-Command pythonw.exe).Source
   $a = New-ScheduledTaskAction -Execute $py -Argument '"<repo>\tools\report-receiver\receiver.py"'
   $t1 = New-ScheduledTaskTrigger -AtLogOn
   $t2 = New-ScheduledTaskTrigger -Once -At (Get-Date) -RepetitionInterval (New-TimeSpan -Minutes 5)
   $s = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
   Register-ScheduledTask -TaskName 'BetterSPICE Reports (keep running)' -Action $a -Trigger $t1,$t2 -Settings $s
   ```

The receiver writes `receiver.log` in the reports folder (no token in it). It holds the loopback port 8791 while it runs,
which is how a second copy knows to exit. A report is deleted on the Worker only after all its files are written; if
saving fails it stays there and the next pull tries again.

## Report emails

Every report or suggestion whose contact field holds one email address is also mailed to the developer's inbox, after
its folder is written. A report without an address sends no mail. The mail:

- From our own sending address, never the user's. To the developer's inbox. **Reply-To is the user's address**, so Reply
  in any mail program answers them.
- Subject: `BetterSPICE bug report: <summary> [<id>]` (or `BetterSPICE suggestion: ...`).
- Body: what the user wrote, in full, then the report id, kind, received time, version, build, system, the contact and
  what is attached, then the whole diagnostics text (versions, the parts list, the log tail).
- Attachments: the circuit (`.bsc`), the screenshot and the pictures, the same files as in the folder.

It goes out through the project's Purelymail account (the one the release emails use) over SMTP with TLS. Nothing about
it is in git: the settings are in `%USERPROFILE%\.bspicesim\report-mail.json` and the password in
`%USERPROFILE%\.bspicesim\report-mail-password`.

1. `report-mail.json` (all keys but `to` and `smtp_user` are optional):

   ```json
   {"to": "<your inbox>", "smtp_user": "<the Purelymail address that sends>",
    "from": "BetterSPICE reports <the same address>",
    "smtp_host": "mailserver.purelymail.com", "smtp_port": 465, "security": "ssl"}
   ```

2. `report-mail-password`: a Purelymail app password for `smtp_user`, one line, nothing else. Without it the mails wait.
3. Restart the receiver (end the `pythonw ... receiver.py` process, the scheduled task starts it again within 5 minutes).
4. Look at a mail without sending it: `python tools\report-receiver\receiver.py --mail "D:\BetterSPICE Reports\<folder>" --eml D:\report.eml`.
   Send one report by hand (an older one too): the same without `--eml`.

A mail that cannot go out (no password yet, the server down) waits in `mail-state.json` in the reports folder and is tried
again 1, 2, 4 ... then 60 minutes apart, 24 times, so a password saved later still sends what came in before. The same
file lists the reports already mailed, so a report saved twice is mailed once. `receiver.log` says when each mail went
out or why not, without the password or any address.

## Test offline (never the live service)

- Worker: `node --test ui/tests/web-report-worker.test.mjs` (the Worker against SQLite built from the schema) and
  `node --test ui/tests/report-send.test.mjs` (the dialog's report through the Worker).
- Desktop sending: `cargo test -p bs-update --features net --lib bugreport`.
- Local Worker: `npx wrangler@4 d1 execute bspice-reports --local --file=web/report/schema.sql --config web/report/wrangler.dev.jsonc`,
  then `npx wrangler@4 dev --local --config web/report/wrangler.dev.jsonc --port 8797`. Point the app at it:
  the desktop app with the environment variable `BS_REPORT_URL=http://127.0.0.1:8797`, the web app (a local build on port
  4433) with `localStorage['bs.reportUrl'] = 'http://127.0.0.1:8797'`. Only loopback addresses are taken from either.
- Receiver: `python -I tools/report-receiver/test_receiver.py` (unit tests, report emails against a loopback SMTP server,
  and a pull from the local Worker when it runs). It never reads the real mail settings.
- Whole dialog in a browser: `node tools/qa/v3-report-send.mjs --url http://localhost:4433/`.
