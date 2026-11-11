-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionApplicationA.dhall | FileCheck %s

-- CHECK: {{Bool}}
