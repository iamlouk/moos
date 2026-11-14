-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeEmptyAlternativeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
