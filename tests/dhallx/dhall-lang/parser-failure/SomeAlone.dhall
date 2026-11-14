-- RUN: not %dhall --parse %lang/tests/parser/failure/unit/SomeAlone.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
