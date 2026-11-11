-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IfA.dhall | FileCheck %s

-- CHECK: {{Bool}}
