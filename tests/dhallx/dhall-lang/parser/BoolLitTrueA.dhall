-- RUN: %dhall --parse %lang/tests/parser/success/unit/BoolLitTrueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{True}}
