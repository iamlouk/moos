-- Regression: --text prints a normalized Text value raw (no quotes), like the
-- official `dhall text` subcommand
-- RUN: %dhall --text < %s | FileCheck %s
-- CHECK: hello world
"hello world"
