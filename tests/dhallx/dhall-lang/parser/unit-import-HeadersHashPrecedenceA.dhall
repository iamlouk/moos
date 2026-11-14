-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/HeadersHashPrecedenceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com/foo using \(\./headers sha256:0000000000000000000000000000000000000000000000000000000000000000\)}}
