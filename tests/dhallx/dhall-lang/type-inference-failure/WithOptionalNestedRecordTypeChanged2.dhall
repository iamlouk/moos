-- RUN: not %dhall --check %lang/tests/type-inference/failure/unit/WithOptionalNestedRecordTypeChanged2.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
