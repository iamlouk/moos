-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitTrailingCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = 0, y = 1 [}]}}
