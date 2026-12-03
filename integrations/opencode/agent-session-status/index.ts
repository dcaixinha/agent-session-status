import type { Plugin } from "@opencode/plugin"
import { spawn } from "node:child_process"

const relevantEvents = [
  "session.created",
  "session.moved",
  "session.deleted",
  "session.execution.started",
  "session.execution.succeeded",
  "session.execution.failed",
  "session.execution.interrupted",
  "session.status",
  "session.idle",
  "permission.asked",
  "permission.replied",
  "form.created",
  "form.replied",
  "form.cancelled",
] as const

type Location = { directory: string; workspaceID?: string }
type ForwardedEvent = {
  id?: string
  type: string
  location?: Location
  data?: { sessionID?: string; location?: Location; form?: { sessionID?: string } }
}
type SessionLookup = (sessionID: string) => Promise<{ parentID?: string; location: Location }>

// OpenCode starts one plugin instance per loaded location, and every instance
// receives the whole server event stream. Instances share this module, so the
// first instance to see an event ID claims it and one queue preserves order.
const claimed = new Set<string>()
let queue = Promise.resolve()

// Many events carry no location. Directories are learned from session
// creation, or from one lookup the first time a session's creation was missed
// (for example, sessions that existed before the plugin loaded).
const directories = new Map<string, Location>()

function claim(id: unknown) {
  if (typeof id !== "string") return true
  if (claimed.has(id)) return false
  claimed.add(id)
  if (claimed.size > 1024) claimed.delete(claimed.values().next().value!)
  return true
}

function sessionOf(event: ForwardedEvent) {
  const id = event.data?.sessionID ?? event.data?.form?.sessionID
  return id?.startsWith("ses") ? id : undefined
}

async function prepare(event: ForwardedEvent, lookup: SessionLookup): Promise<ForwardedEvent[]> {
  const sessionID = sessionOf(event)
  if (!sessionID) return [event]
  if (event.type === "session.deleted") {
    directories.delete(sessionID)
    return [event]
  }
  if (event.type === "session.created" || event.type === "session.moved") {
    const location = event.data?.location ?? event.location
    if (location) directories.set(sessionID, location)
    return [event]
  }

  const known = directories.get(sessionID)
  if (known) return [event.location ? event : { ...event, location: known }]

  try {
    const session = await lookup(sessionID)
    directories.set(sessionID, session.location)
    const created: ForwardedEvent = {
      type: "session.created",
      location: session.location,
      data: { sessionID, ...(session.parentID ? { parentID: session.parentID } : {}), location: session.location },
    }
    return [created, event.location ? event : { ...event, location: session.location }]
  } catch {
    return [event]
  }
}

function forward(event: unknown) {
  return new Promise<void>((resolve) => {
    const child = spawn("agent-session-status", ["event", "opencode"], {
      stdio: ["pipe", "ignore", "ignore"],
    })
    child.on("error", () => resolve())
    child.on("close", () => resolve())
    child.stdin.on("error", () => {})
    child.stdin.end(JSON.stringify(event))
  })
}

async function deliver(event: ForwardedEvent, lookup: SessionLookup) {
  for (const prepared of await prepare(event, lookup)) await forward(prepared)
}

export default {
  id: "agent-session-status",
  setup(ctx) {
    const controller = new AbortController()
    const lookup: SessionLookup = (sessionID) => ctx.session.get({ sessionID })

    void (async () => {
      for await (const event of ctx.event.subscribe({
        types: [...relevantEvents],
        signal: controller.signal,
      })) {
        if (!claim(event.id)) continue
        queue = queue.then(() => deliver(event as ForwardedEvent, lookup)).catch(() => {})
      }
    })().catch((error) => {
      if (!controller.signal.aborted) console.warn("agent-session-status subscription:", error)
    })

    return () => controller.abort()
  },
} satisfies Plugin.Plugin
