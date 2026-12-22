# Sourced by setup after the standard Turbo and XRT installation.
# Extract dependencies locally. Do not run package install scripts or start FLM.
dev_package() {
    local file=${1##*/}
    download "https://archive.ubuntu.com/ubuntu/pool/$1" "$root/downloads/$file" "$2"
    dpkg-deb -x "$root/downloads/$file" "$root/xrt-dev"
}
dev_package universe/x/xrt/libxrt-dev_2.21.75+dfsg-4_amd64.deb 2932df269c3cf20d606b4cab2427a2279c09ea36ef64d66212986baf9bc129b1
dev_package main/u/util-linux/uuid-dev_2.41.3-3ubuntu2_amd64.deb c3a6880fee02053cc4652e694f5fe55e102af94f4d8755a43cee337a24ba46a5

flm=fastflowlm_1.0.17_ubuntu26.04_amd64.deb
download "https://github.com/ROCm/FastFlowLM/releases/download/v1.0.17/$flm" \
    "$root/downloads/$flm" 5d81e139324703ca36fb748ecd1a6b2b36be9f30d201a885b4774f7dd90d5e59
mkdir -p "$root/flm" "$root/parakeet/model" "$root/parakeet/include"
dpkg-deb --fsys-tarfile "$root/downloads/$flm" | tar -xf - -C "$root/flm" \
    ./opt/fastflowlm/lib/libparakeet_tdt_npu.so \
    ./opt/fastflowlm/share/flm/xclbins/Parakeet-TDT-0.6B-v3-NPU2

headers=https://raw.githubusercontent.com/ROCm/FastFlowLM/4ea2b6c71d697e6b8514b27a2c655684e220766f/flm-dev-kit/FLM_DLL/include
while read -r sha file; do
    mkdir -p "$(dirname "$root/parakeet/include/$file")"
    download "$headers/$file" "$root/parakeet/include/$file" "$sha"
done < parakeet-headers.sha256
# Ubuntu's linux-libc-dev ships these UAPI headers under drm/.
ln -sfn /usr/include/drm "$root/parakeet/include/libdrm"

weights=https://huggingface.co/FastFlowLM/Parakeet-TDT-0.6B-v3-NPU2/resolve/77208f6d44ce1f9bfa2462c52cfd6acaca773785
parakeet_file() {
    download "$weights/$1" "$root/parakeet/model/$1" "$2"
}
parakeet_file config.json e747b85e1bdfd300c8b8ac63bac8dd5221f8fe9bc275b48d06c735fcd6971b6e
parakeet_file processor_config.json 8346a93a3b987fa1dec57a78f045cd0817d21786589a5a096b41a57a446fd1d7
parakeet_file tokenizer.json bd321b096832a3f270bd3b2a88823957920f1a5c5ada71114a26ea729d0cbe91
parakeet_file model.safetensors 1c2275c75dab54471db903801b4f4b7f725e86e2b1c2374aac1334868909e47a
cmake -S . -B "$root/cpu" -DDUPLEX_PARAKEET=ON -DWHISPER_VITISAI=OFF -DCMAKE_BUILD_TYPE=Release
cmake --build "$root/cpu" --target parakeet_worker --parallel 4
