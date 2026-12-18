#!/usr/bin/env python3
import argparse
from pathlib import Path

import onnx
from onnx import TensorProto, helper


def fuse(source: Path, target: Path) -> None:
    model = onnx.load(str(source))
    if len(model.graph.output) != 1:
        raise ValueError(f'expected one output, got {len(model.graph.output)}')
    output = model.graph.output[0]
    dims = output.type.tensor_type.shape.dim
    if len(dims) < 2:
        raise ValueError(f'expected rank >= 2 output, got {len(dims)}')
    shape = [
        dim.dim_value if dim.HasField('dim_value') else dim.dim_param
        for dim in dims[:2]
    ]
    source_name = output.name
    model.graph.node.extend([
        helper.make_node(
            'ArgMax',
            [source_name],
            ['rec_tokens'],
            name='rec_argmax',
            axis=2,
            keepdims=0,
        ),
        helper.make_node(
            'ReduceMax',
            [source_name],
            ['rec_max'],
            name='rec_max',
            axes=[2],
            keepdims=1,
        ),
        helper.make_node(
            'Sub',
            [source_name, 'rec_max'],
            ['rec_shifted'],
            name='rec_shifted',
        ),
        helper.make_node(
            'Exp',
            ['rec_shifted'],
            ['rec_exp'],
            name='rec_exp',
        ),
        helper.make_node(
            'ReduceSum',
            ['rec_exp'],
            ['rec_sums'],
            name='rec_sums',
            axes=[2],
            keepdims=0,
        ),
    ])
    del model.graph.output[:]
    model.graph.output.extend([
        helper.make_tensor_value_info('rec_tokens', TensorProto.INT64, shape),
        helper.make_tensor_value_info('rec_sums', TensorProto.FLOAT, shape),
    ])
    onnx.checker.check_model(model)
    onnx.save(model, str(target))


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument('source', type=Path)
    parser.add_argument('target', type=Path)
    args = parser.parse_args()
    fuse(args.source, args.target)
    print(f'{args.source} -> {args.target}')


if __name__ == '__main__':
    main()
