-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithOptionalTypeUnchangedA.dhall | FileCheck %s

-- CHECK: {{Optional Natural}}
