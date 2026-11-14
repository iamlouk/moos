-- RUN: %dhall --parse %lang/tests/parser/success/unit/TimeLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{12:00:00}}
