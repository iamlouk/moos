-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitSomeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] Some = 0 [}]}}
