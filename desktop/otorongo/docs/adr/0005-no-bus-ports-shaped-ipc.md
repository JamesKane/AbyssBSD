# ADR-0005: no message bus; port-shaped IPC through a bootstrap registry

- Status: Proposed
- Date: 2026-11-27
- See: [SERVICES-IPC-BUNDLES](../design/SERVICES-IPC-BUNDLES.md)

## Context

ADE rejected a session bus: it is ambient authority, it is a party line,
and it means a large C parser running with your authority. ADE shipped
`dbus-daemon` once and called it "a mistake, not a decision". AbyssBSD-Rust
forbids D-Bus in the core session. Jaguar itself found services through the
Mach bootstrap server, and the personality will have real Mach ports.

## Decision

- Services are found through `bootstrapd`: look up a name, get a connected
  `SOCK_SEQPACKET` fd, then talk directly. `bootstrapd` never routes.
- Messages use CurrentIPC framing with fd passing and sealed shm for large
  payloads, and stubs are generated from a small IDL (MIG's role).
- Distributed notifications are a service (`notifyd`), not a broadcast
  medium.
- D-Bus exists only as `dbus-bridge`, which answers for Otorongo's own
  services and never connects apps to each other.

## Consequences

- Services map one-to-one onto Mach bootstrap and send rights in the
  personality.
- Foreign apps that need a real bus for app-to-app features lose them;
  these are tracked per app.
