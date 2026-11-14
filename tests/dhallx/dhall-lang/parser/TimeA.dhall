-- RUN: %dhall --parse %lang/tests/parser/success/unit/TimeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Time}}
