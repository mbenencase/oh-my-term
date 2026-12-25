# Guidelines

## Overview

`oh-my-term` is a terminal for the new AI era.

## Context

New to this repository? Start at `docs/README.md`: it links, level by level, to the decisions, the architecture and each area. Read only as deep as the task needs.

## Workflow

1. When an issue is found, add it to GitHub describing the steps for reproduction.
2. When a PR is made, you must use `the-judge` to check against.
3. When `the-judge` runs and all checks pass, you can automatically merge the commit into `main`.
4. `main` branch is the release version.
5. `development` is a copy of `main` with couple of commits ahead.
6. After a new release, write down the changes to an append-only `CHANGELOG.md` file.

