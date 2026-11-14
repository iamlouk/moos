-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = 1, y = 2 [}]}}
