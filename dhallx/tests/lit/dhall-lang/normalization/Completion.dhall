-- XFAIL: *
-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/CompletionA.dhall | FileCheck %s

-- CHECK: {{[{]=[}]}}
