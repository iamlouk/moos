-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitPunSomeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] Some = Some [}]}}
