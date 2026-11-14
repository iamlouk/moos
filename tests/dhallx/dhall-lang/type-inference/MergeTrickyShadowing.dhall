-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeTrickyShadowingA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
