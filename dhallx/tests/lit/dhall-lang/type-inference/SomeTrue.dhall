-- RUN: %dhall --check %lang/tests/type-inference/success/unit/SomeTrueA.dhall | FileCheck %s

-- CHECK: {{Optional Bool}}
