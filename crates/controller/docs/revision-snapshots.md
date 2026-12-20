# Revision snapshots

This page explains how the controller writes and prunes the `AgentRevision` snapshots of a released service (AD-088).
It belongs to [aap-controller](../README.md).

## What it does

After each pass that resolves a release, `revision_snapshot.rs` makes one `AgentRevision` for each live revision that has none.
It creates the object and never patches its spec. The API server holds the identity and the digests of the spec fixed, and
`resolved.digest` makes any change to `config` show as `Reproducible=False`. The service owns the object.

It then deletes the snapshots past `Options::revisions_keep` (the file's `revisions.keep`, default 20). It never deletes one that
is live, named by a channel, or `Draining`.

It writes the `Reproducible` condition: whether the recorded config resolves, now, to the recorded digest.

## Failure

The step is best effort. A cluster without the CRD, or an API error, is a warning, and the service runs.

## Rights

The Role gains `create` and `delete` on `agentrevisions`, and `patch` on their status.
