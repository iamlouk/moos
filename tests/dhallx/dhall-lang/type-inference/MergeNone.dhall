-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeNoneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
