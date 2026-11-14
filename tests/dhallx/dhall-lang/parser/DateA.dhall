-- RUN: %dhall --parse %lang/tests/parser/success/unit/DateA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Date}}
