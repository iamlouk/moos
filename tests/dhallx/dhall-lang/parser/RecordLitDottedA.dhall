-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordLitDottedA.dhall | FileCheck %s

-- CHECK: {{[{] x = [{] y = [{] z = 1 [}] [}] [}]}}
