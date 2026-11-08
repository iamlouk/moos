-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TrueA.dhall | FileCheck %s

-- CHECK: {{Bool}}
