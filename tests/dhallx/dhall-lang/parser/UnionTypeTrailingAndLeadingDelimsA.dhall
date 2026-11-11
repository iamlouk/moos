-- RUN: %dhall --parse %lang/tests/parser/success/unit/UnionTypeTrailingAndLeadingDelimsA.dhall | FileCheck %s

-- CHECK: {{<x : T \| y : U>}}
