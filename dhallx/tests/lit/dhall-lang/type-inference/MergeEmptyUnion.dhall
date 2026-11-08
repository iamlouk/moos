-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeEmptyUnionA.dhall | FileCheck %s

-- CHECK: {{forall x : <> -> Bool}}
