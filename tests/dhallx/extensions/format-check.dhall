-- `--format --format-check` fails on unformatted input and succeeds on the
-- formatted output (idempotency).
-- RUN: not %dhall --format --format-check < %s 2>&1
-- RUN: %dhall --format < %s | %dhall --format --format-check
{   a = 1,   b = 2 }
