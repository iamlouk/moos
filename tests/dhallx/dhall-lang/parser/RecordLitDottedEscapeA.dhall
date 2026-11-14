-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitDottedEscapeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x\.y = [{] z = 1 [}] [}]}}
