-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitDottedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x = [{] y = [{] z = 1 [}] [}] [}]}}
