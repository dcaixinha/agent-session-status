import { spawn, spawnSync } from "node:child_process"
import { existsSync, readFileSync, rmSync } from "node:fs"

type Route = { type: string; sessionID?: string }
type Context = {
  ui: {
    router: { current(): Route; navigate(route: Route): void }
    tabs: { enabled(): boolean; list(): { sessionID: string }[]; focus(sessionID: string): void }
  }
}
type Report = { active: string | null; sessions: string[]; server: string | null }

const POLL_MS = 500
const REFRESH_MS = 30_000

// The server this client is connected to when started with --server, which
// lets the CLI tie it to imported sessions published with that endpoint.
function server(): string | null {
  const args = process.argv
  const index = args.indexOf("--server")
  if (index >= 0) return args[index + 1] ?? null
  return args.find((arg) => arg.startsWith("--server="))?.slice("--server=".length) ?? null
}

function shown(context: Context): Report {
  const route = context.ui.router.current()
  const active = route.type === "session" && route.sessionID ? route.sessionID : null
  const tabs = context.ui.tabs.enabled() ? context.ui.tabs.list().map((tab) => tab.sessionID) : []
  return { active, sessions: [...new Set(active ? [...tabs, active] : tabs)], server: server() }
}

// Reports what this client shows. The CLI identifies this process through its
// ancestry and prints the file where focus requests for this client appear.
function report(value: Report) {
  return new Promise<string | undefined>((resolve) => {
    const child = spawn("agent-session-status", ["client", "opencode"], {
      stdio: ["pipe", "pipe", "ignore"],
    })
    let output = ""
    child.stdout.on("data", (chunk) => (output += chunk))
    child.on("error", () => resolve(undefined))
    child.on("close", (code) => resolve(code === 0 ? output.trim() : undefined))
    child.stdin.on("error", () => {})
    child.stdin.end(JSON.stringify(value))
  })
}

function show(context: Context, sessionID: string) {
  if (context.ui.tabs.enabled()) context.ui.tabs.focus(sessionID)
  else context.ui.router.navigate({ type: "session", sessionID })
}

export default {
  id: "agent-session-status.tui",
  setup(context: Context) {
    let sent = ""
    let sentAt = 0
    let reporting = false
    let requestPath: string | undefined

    const tick = () => {
      try {
        if (requestPath && existsSync(requestPath)) {
          const sessionID = readFileSync(requestPath, "utf8").trim()
          rmSync(requestPath, { force: true })
          if (sessionID) show(context, sessionID)
        }
        const current = shown(context)
        const serialized = JSON.stringify(current)
        if (reporting || (serialized === sent && Date.now() - sentAt < REFRESH_MS)) return
        reporting = true
        void report(current).then((path) => {
          // A failed report is retried at the next refresh, not every poll.
          reporting = false
          sent = serialized
          sentAt = Date.now()
          if (path !== undefined) requestPath = path || undefined
        })
      } catch {
        // Best effort: the status bar is optional for the TUI.
      }
    }

    const timer = setInterval(tick, POLL_MS)
    tick()
    return () => {
      clearInterval(timer)
      spawnSync("agent-session-status", ["client", "opencode"], {
        input: "{}",
        stdio: ["pipe", "ignore", "ignore"],
        timeout: 2000,
      })
    }
  },
}
