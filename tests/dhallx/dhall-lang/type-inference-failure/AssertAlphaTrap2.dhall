-- RUN: not %dhall --check %lang/tests/type-inference/failure/unit/AssertAlphaTrap2.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
