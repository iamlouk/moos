-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ShowConstructorNonEmptyA.dhall | FileCheck %s

-- CHECK: {{Text}}
