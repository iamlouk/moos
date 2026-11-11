-- RUN: env HOME=%S/data %dhall --normalize < %s | FileCheck %s
-- CHECK: 99
~/hello.dhall
