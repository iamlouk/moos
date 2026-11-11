-- RUN: %dhall --parse %lang/tests/parser/success/unit/RecordProjectionByTypeEmptyA.dhall | FileCheck %s

-- CHECK: {{[{] a = 1, b = 2 [}]\.\([{][}]\)}}
