-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/AsLocationEnvA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{env:HOME as Location}}
