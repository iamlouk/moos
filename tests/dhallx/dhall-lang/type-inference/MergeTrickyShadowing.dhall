-- RUN: %dhall --check %lang/tests/type-inference/success/unit/MergeTrickyShadowingA.dhall | FileCheck %s

-- CHECK: {{Bool}}
