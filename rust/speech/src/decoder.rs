// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! Whisper's text decoder with a memory: each step looks at the new word only.
//!
//! Why: candle's own decoder reads the whole sentence again for each word, so a caption of 30 words cost 15 times the
//! work. Here each layer keeps the keys and values of the words so far, and those of the sound (made one time for each
//! phrase). The numbers are the same (test `the_memory_changes_nothing` in whisper.rs). Used by: whisper.rs.

use candle_core::{Device, Result, Tensor, D};
use candle_nn::{embedding, layer_norm, linear, linear_no_bias, ops::softmax_last_dim, Embedding, LayerNorm, Linear, Module, VarBuilder};
use candle_transformers::models::whisper::Config;

/// One attention: to the words so far, or to the sound.
struct Attention {
    query: Linear,
    key: Linear,
    value: Linear,
    out: Linear,
    heads: usize,
    /// The keys (already turned and scaled) and values that it keeps.
    kept: Option<(Tensor, Tensor)>,
}

impl Attention {
    fn load(width: usize, heads: usize, weights: VarBuilder) -> Result<Attention> {
        Ok(Attention { query: linear(width, width, weights.pp("q_proj"))?, key: linear_no_bias(width, width, weights.pp("k_proj"))?, value: linear(width, width, weights.pp("v_proj"))?, out: linear(width, width, weights.pp("out_proj"))?, heads, kept: None })
    }
    /// Splits a tensor into its heads: (1, heads, words, width).
    fn split(&self, input: &Tensor) -> Result<Tensor> {
        let (batch, word_count, width) = input.dims3()?;
        input.reshape((batch, word_count, self.heads, width / self.heads))?.transpose(1, 2)?.contiguous()
    }
    /// Gives the keys and values of `input`.
    fn pair(&self, input: &Tensor) -> Result<(Tensor, Tensor)> {
        Ok((self.split(&self.key.forward(input)?)?.transpose(2, 3)?.contiguous()?, self.split(&self.value.forward(input)?)?))
    }
    /// Looks from `input` at what is kept. `mask` hides the words that come later.
    fn look(&self, input: &Tensor, mask: Option<&Tensor>) -> Result<Tensor> {
        let (keys, values) = self.kept.as_ref().ok_or_else(|| candle_core::Error::Msg("nothing kept".into()))?;
        let queries = self.split(&self.query.forward(input)?)?;
        let mut scores = (queries.matmul(keys)? / ((input.dim(D::Minus1)? / self.heads) as f64).sqrt())?;
        if let Some(hidden) = mask {
            scores = scores.broadcast_add(hidden)?;
        }
        self.out.forward(&softmax_last_dim(&scores)?.matmul(values)?.transpose(1, 2)?.flatten_from(2)?)
    }
}

/// One layer: the words, the sound, then the two linears.
struct Layer {
    words: Attention,
    words_normaliser: LayerNorm,
    sound: Attention,
    sound_normaliser: LayerNorm,
    up: Linear,
    down: Linear,
    output_normaliser: LayerNorm,
}

/// The decoder of one model.
pub struct Decoder {
    words: Embedding,
    places: Tensor,
    layers: Vec<Layer>,
    final_normaliser: LayerNorm,
    /// The word table, turned: it changes the last layer into the chance of each word.
    table: Tensor,
    /// The count of words that the layers have kept.
    at: usize,
}

impl Decoder {
    /// Loads the decoder from the model's `model.decoder`.
    pub fn load(weights: VarBuilder, configuration: &Config) -> Result<Decoder> {
        let (width, heads) = (configuration.d_model, configuration.decoder_attention_heads);
        let words = embedding(configuration.vocab_size, width, weights.pp("embed_tokens"))?;
        let layers = (0..configuration.decoder_layers).map(|layer_index| {
            let layer_weights = weights.pp(format!("layers.{layer_index}"));
            Ok(Layer {
                words: Attention::load(width, heads, layer_weights.pp("self_attn"))?,
                words_normaliser: layer_norm(width, 1e-5, layer_weights.pp("self_attn_layer_norm"))?,
                sound: Attention::load(width, heads, layer_weights.pp("encoder_attn"))?,
                sound_normaliser: layer_norm(width, 1e-5, layer_weights.pp("encoder_attn_layer_norm"))?,
                up: linear(width, 4 * width, layer_weights.pp("fc1"))?,
                down: linear(4 * width, width, layer_weights.pp("fc2"))?,
                output_normaliser: layer_norm(width, 1e-5, layer_weights.pp("final_layer_norm"))?,
            })
        }).collect::<Result<Vec<_>>>()?;
        let table = words.embeddings().t()?.contiguous()?;
        Ok(Decoder { places: weights.get((configuration.max_target_positions, width), "embed_positions.weight")?, final_normaliser: layer_norm(width, 1e-5, weights.pp("layer_norm"))?, words, layers, table, at: 0 })
    }

    /// Begins a phrase: forgets the words and takes the sound (the encoder's output).
    pub fn begin(&mut self, sound: &Tensor) -> Result<()> {
        self.at = 0;
        for layer in &mut self.layers {
            layer.words.kept = None;
            layer.sound.kept = Some(layer.sound.pair(sound)?);
        }
        Ok(())
    }

    /// Takes the next words. Gives, for each one, the score of each word that can come after it: (words, vocabulary).
    pub fn step(&mut self, new: &[u32]) -> Result<Tensor> {
        let new_count = new.len();
        let word_ids = Tensor::new(new, &Device::Cpu)?.unsqueeze(0)?;
        let mut state = self.words.forward(&word_ids)?.broadcast_add(&self.places.narrow(0, self.at, new_count)?)?;
        // More than one word (the start only): each one sees itself and those before it.
        let mask = if new_count > 1 {
            let all = self.at + new_count;
            let mask_values: Vec<f32> = (0..new_count).flat_map(|word_index| (0..all).map(move |position_index| if position_index > all - new_count + word_index { f32::NEG_INFINITY } else { 0.0 })).collect();
            Some(Tensor::from_vec(mask_values, (new_count, all), &Device::Cpu)?)
        } else {
            None
        };
        for layer in &mut self.layers {
            let normalized = layer.words_normaliser.forward(&state)?;
            let (keys, values) = layer.words.pair(&normalized)?;
            layer.words.kept = Some(match layer.words.kept.take() {
                Some((kept_keys, kept_values)) => (Tensor::cat(&[&kept_keys, &keys], 3)?, Tensor::cat(&[&kept_values, &values], 2)?),
                None => (keys, values),
            });
            state = (&state + layer.words.look(&normalized, mask.as_ref())?)?;
            state = (&state + layer.sound.look(&layer.sound_normaliser.forward(&state)?, None)?)?;
            state = (&state + layer.down.forward(&layer.up.forward(&layer.output_normaliser.forward(&state)?)?.gelu()?)?)?;
        }
        self.at += new_count;
        self.final_normaliser.forward(&state)?.squeeze(0)?.matmul(&self.table)
    }
}
