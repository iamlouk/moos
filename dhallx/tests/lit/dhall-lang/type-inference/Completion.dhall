-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/CompletionA.dhall | FileCheck %s

-- CHECK: {{[{] default : [{][}], Type : Type [}]}}
