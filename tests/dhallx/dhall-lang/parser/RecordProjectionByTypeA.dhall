-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordProjectionByTypeA.dhall | FileCheck %s

-- CHECK: {{[{] a = 1, b = 2 [}]\.\([{] a : Natural [}]\)}}
