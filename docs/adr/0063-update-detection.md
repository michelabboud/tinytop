# 0063 · Explicit checks for published TinyTop releases

## Context

A local monitor should stay quiet on the network unless a local operator
requests a check. Source builds can be ahead of the public binaries. An
imported dashboard profile is portable and cannot grant network consent.

## Decision

The CLI accepts one explicit check. The daemon accepts a manual request or
a change to daily checks only from loopback with the settings token. The
daily choice is off by default and lives outside imported dashboard settings.
A read of the cached answer never contacts GitHub. A separate background
task performs checks without blocking collection or holding a database
connection over network I/O.

Only the fixed GitHub latest-release endpoint is queried. Reject redirects,
incomplete platform assets and non-stable versions. Construct links locally
from validated numeric version components. The check never retrieves an
artifact, executes a command or changes the installation.

## Alternatives rejected

Enabling daily checks on upgrade would disclose the user's address without
consent. Storing the option in dashboard exports would let another machine
enable requests. Treating a checksum as proof of publisher identity would
be insufficient for installation.

## Consequences

GitHub learns the source address of a requested check. Each daemon keeps
its own last success and retry schedule. Offline monitoring continues.
An unrecognized installation receives a guide link instead of guessed
package-manager instructions. A future installer needs separate approval
and provenance verification.

## Status

Accepted 2027-01-01.
