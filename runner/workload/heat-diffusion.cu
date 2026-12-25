// Deterministic integer 2D heat-diffusion worker for NVIDIA GPUs.
// Protocol (little-endian):
//   stdin: n, iterations, sweepCount, then for each sweep: diffusivityMilli + n*n int32 grid
//   stdout: for each sweep: n*n int32 grid
// Pause/stop: reads /scratch/control.json between iterations when present.
#include <cuda_runtime.h>
#include <cstdio>
#include <cstdlib>
#include <cstdint>
#include <cstring>
#include <vector>
#include <string>
#include <fstream>
#include <thread>
#include <chrono>

__global__ void heatStep(const int* src, int* dst, int n, int diffusivityMilli) {
  int j = blockIdx.x * blockDim.x + threadIdx.x;
  int i = blockIdx.y * blockDim.y + threadIdx.y;
  if (i <= 0 || j <= 0 || i >= n - 1 || j >= n - 1) return;
  int idx = i * n + j;
  int c = src[idx];
  int lap = src[idx - n] + src[idx + n] + src[idx - 1] + src[idx + 1] - 4 * c;
  dst[idx] = c + (diffusivityMilli * lap) / 1000;
}

static void die(const char* msg) {
  std::fprintf(stderr, "%s\n", msg);
  std::exit(1);
}

static bool controlFlag(const char* key) {
  std::ifstream in("/scratch/control.json");
  if (!in) return false;
  std::string text((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
  std::string needle = std::string("\"") + key + "\":true";
  std::string needleSp = std::string("\"") + key + "\": true";
  return text.find(needle) != std::string::npos || text.find(needleSp) != std::string::npos;
}

static void waitIfPaused() {
  while (controlFlag("paused")) {
    if (controlFlag("stop")) std::exit(3);
    std::this_thread::sleep_for(std::chrono::milliseconds(25));
  }
  if (controlFlag("stop")) std::exit(3);
}

int main() {
  int n = 0, iterations = 0, sweepCount = 0;
  if (std::fread(&n, 4, 1, stdin) != 1) die("missing n");
  if (std::fread(&iterations, 4, 1, stdin) != 1) die("missing iterations");
  if (std::fread(&sweepCount, 4, 1, stdin) != 1) die("missing sweepCount");
  if (n < 8 || n > 256 || iterations < 1 || sweepCount < 1) die("bad header");
  size_t count = static_cast<size_t>(n) * static_cast<size_t>(n);

  int *a = nullptr, *b = nullptr;
  if (cudaMalloc(&a, count * sizeof(int)) != cudaSuccess) die("cudaMalloc a");
  if (cudaMalloc(&b, count * sizeof(int)) != cudaSuccess) die("cudaMalloc b");
  dim3 block(16, 16);
  dim3 grid((n + 15) / 16, (n + 15) / 16);

  for (int s = 0; s < sweepCount; s++) {
    int diffusivityMilli = 0;
    if (std::fread(&diffusivityMilli, 4, 1, stdin) != 1) die("missing diffusivity");
    std::vector<int> host(count);
    if (std::fread(host.data(), sizeof(int), count, stdin) != count) die("short grid");
    cudaMemcpy(a, host.data(), count * sizeof(int), cudaMemcpyHostToDevice);
    cudaMemcpy(b, host.data(), count * sizeof(int), cudaMemcpyHostToDevice);
    for (int t = 0; t < iterations; t++) {
      waitIfPaused();
      heatStep<<<grid, block>>>(a, b, n, diffusivityMilli);
      int* tmp = a;
      a = b;
      b = tmp;
    }
    cudaDeviceSynchronize();
    cudaMemcpy(host.data(), a, count * sizeof(int), cudaMemcpyDeviceToHost);
    std::fwrite(host.data(), sizeof(int), count, stdout);
    std::fflush(stdout);
  }
  cudaFree(a);
  cudaFree(b);
  return 0;
}
