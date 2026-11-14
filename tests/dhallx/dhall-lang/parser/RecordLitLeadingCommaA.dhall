-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitLeadingCommaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = 0, y = 1 [}]}}
