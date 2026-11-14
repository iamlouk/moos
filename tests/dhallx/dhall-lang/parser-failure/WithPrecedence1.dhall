-- RUN: not %dhall --parse %lang/tests/parser/failure/unit/WithPrecedence1.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
