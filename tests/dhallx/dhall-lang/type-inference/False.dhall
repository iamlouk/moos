-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FalseA.dhall | FileCheck %s

-- CHECK: {{Bool}}
