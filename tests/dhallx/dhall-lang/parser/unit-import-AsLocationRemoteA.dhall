-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/AsLocationRemoteA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://prelude\.dhall-lang\.org/package\.dhall as Location}}
